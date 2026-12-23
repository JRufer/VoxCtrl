//! Skills that run by themselves, such as a morning briefing
//! (docs/daily.md). A skill's schedule is a
//! five-field cron line in its `SKILL.md`; the service only keeps it, and the
//! device the person chose runs it in their local time.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Datelike, TimeZone, Timelike, Utc};
use tokio::sync::mpsc;

use crate::{Agent, AgentLink, Clock, SkillInfo, TurnEvent};

/// A device that was asleep or offline still runs a schedule this long after its time.
pub const RUN_GRACE: Duration = Duration::from_secs(3600);
/// A skill never runs by itself more often than this: each run is a turn of the plan.
const MIN_GAP: Duration = Duration::from_secs(3600);

/// Added to the instructions of a run nobody is there for.
const SCHEDULED_INSTRUCTIONS: &str = "VoxCtrl started this turn by itself because the skill's scheduled time has \
come. Follow the skill now. Nobody is there to answer a question or approve anything, so ask nothing and leave out \
what needs an approval. The user reads your reply later, or has it read aloud.";

/// The times a five-field cron line stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: HashSet<u32>,
    hours: HashSet<u32>,
    days: HashSet<u32>,
    months: HashSet<u32>,
    weekdays: HashSet<u32>,
    /// Cron runs on either when both a day of the month and a weekday are given.
    either_day: bool,
}

impl Cron {
    /// `None` when it is not one: numbers, `*`, `-`, `/` and `,` only.
    pub fn parse(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else { return None };
        Some(Self {
            minutes: field(minute, 0, 59)?,
            hours: field(hour, 0, 23)?,
            days: field(day, 1, 31)?,
            months: field(month, 1, 12)?,
            // Sunday is 0 and 7.
            weekdays: field(weekday, 0, 7)?.into_iter().map(|d| d % 7).collect(),
            either_day: !day.starts_with('*') && !weekday.starts_with('*'),
        })
    }

    fn falls_on<Tz: TimeZone>(&self, at: &DateTime<Tz>) -> bool {
        let day = self.days.contains(&at.day());
        let weekday = self.weekdays.contains(&at.weekday().num_days_from_sunday());
        self.minutes.contains(&at.minute())
            && self.hours.contains(&at.hour())
            && self.months.contains(&at.month())
            && if self.either_day { day || weekday } else { day && weekday }
    }

    /// The latest time it fell on in the [`RUN_GRACE`] before `now`, read in
    /// `now`'s time zone.
    pub fn last_due<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
        let zone = now.timezone();
        let minute = now.timestamp().div_euclid(60);
        (0..(RUN_GRACE.as_secs() / 60) as i64)
            .filter_map(|back| zone.timestamp_opt((minute - back) * 60, 0).single())
            .find(|at| self.falls_on(at))
            .map(|at| at.to_utc())
    }
}

fn field(text: &str, min: u32, max: u32) -> Option<HashSet<u32>> {
    let mut out = HashSet::new();
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<usize>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (from, to) = match range.split_once('-') {
            Some((from, to)) => (from.parse().ok()?, to.parse().ok()?),
            None if range == "*" => (min, max),
            None => {
                let one = range.parse().ok()?;
                (one, if step > 1 { max } else { one })
            }
        };
        if from < min || to > max || from > to {
            return None;
        }
        out.extend((from..=to).step_by(step));
    }
    Some(out)
}

/// `skill_md` with its `schedule` set to `schedule`, or without one.
pub fn with_schedule(skill_md: &str, schedule: Option<&str>) -> Result<String, String> {
    if schedule.is_some_and(|s| Cron::parse(s).is_none()) {
        return Err("That is not a time to run at.".into());
    }
    let broken = || "The skill does not start with its name and description between two --- lines.".to_string();
    let mut lines: Vec<&str> = skill_md.lines().collect();
    if lines.first().is_none_or(|l| l.trim_end() != "---") {
        return Err(broken());
    }
    let end = lines.iter().skip(1).position(|l| l.trim_end() == "---").ok_or_else(broken)? + 1;
    let line = schedule.map(|s| format!("schedule: \"{}\"", s.split_whitespace().collect::<Vec<_>>().join(" ")));
    let body = lines.split_off(end);
    lines.retain(|l| !l.starts_with("schedule:"));
    lines.extend(line.as_deref());
    lines.extend(body);
    let mut out = lines.join("\n");
    if skill_md.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// A run the agent could not take on is tried again after this long.
const RETRY_AFTER: Duration = Duration::from_secs(5 * 60);

/// Decides which skills run when, each once.
#[derive(Debug, Default)]
pub struct Planner {
    /// The skills last fetched; `None` until the first time.
    skills: Option<Vec<SkillInfo>>,
    /// The time each skill last ran for, by id. Kept across restarts.
    ran: HashMap<String, DateTime<Utc>>,
    /// Times up to this one do not count, by skill id: its schedule is newer.
    after: HashMap<String, DateTime<Utc>>,
    /// The same for every skill: running schedules was turned on then.
    on_since: Option<DateTime<Utc>>,
    /// When a run last could not start.
    tried: HashMap<String, DateTime<Utc>>,
}

impl Planner {
    pub fn new(ran: HashMap<String, DateTime<Utc>>) -> Self {
        Self { ran, ..Self::default() }
    }

    /// The times to keep for the next start.
    pub fn ran(&self) -> &HashMap<String, DateTime<Utc>> {
        &self.ran
    }

    /// Schedules do not run on this device at `now`. What falls due meanwhile
    /// is not made up for once they do.
    pub fn off(&mut self, now: DateTime<Utc>) {
        self.on_since = Some(now);
    }

    /// Replace the skills with a fresh fetch. A schedule set or changed since
    /// the last one starts with its next time, not the one just gone.
    pub fn update(&mut self, skills: Vec<SkillInfo>, now: DateTime<Utc>) {
        if let Some(before) = &self.skills {
            for s in skills.iter().filter(|s| s.schedule.is_some()) {
                if !before.iter().any(|b| b.id == s.id && b.schedule == s.schedule) {
                    self.after.insert(s.id.clone(), now);
                    self.ran.remove(&s.id);
                    self.tried.remove(&s.id);
                }
            }
        }
        self.skills = Some(skills);
    }

    /// The skills to run at `now`, and the time each was due.
    pub fn due<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Vec<(SkillInfo, DateTime<Utc>)> {
        let long_since = |then: Option<&DateTime<Utc>>, at: DateTime<Utc>, gap: Duration| {
            then.is_none_or(|then| (at - *then).to_std().is_ok_and(|d| d >= gap))
        };
        self.skills
            .iter()
            .flatten()
            .filter(|s| s.enabled)
            .filter_map(|s| Some((s.clone(), Cron::parse(s.schedule.as_deref()?)?.last_due(now)?)))
            .filter(|(s, at)| long_since(self.ran.get(&s.id), *at, MIN_GAP))
            .filter(|(s, _)| long_since(self.tried.get(&s.id), now.to_utc(), RETRY_AFTER))
            .filter(|(s, at)| self.on_since.is_none_or(|t| *at > t) && self.after.get(&s.id).is_none_or(|t| at > t))
            .collect()
    }

    /// `id` is being run for the time `at`, so it is not run for it again.
    pub fn started(&mut self, id: &str, at: DateTime<Utc>) {
        self.ran.insert(id.to_string(), at);
        self.tried.remove(id);
    }

    /// The agent did not take on the run `id` was due for at `at`. True when
    /// it is too late to try again; until then it stays due.
    pub fn refused(&mut self, id: &str, at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        let late = (now + RETRY_AFTER - at).to_std().is_ok_and(|d| d >= RUN_GRACE);
        if !late {
            self.ran.remove(id);
            self.tried.insert(id.to_string(), now);
        }
        late
    }
}

/// How a skill that ran by itself went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scheduled {
    /// The conversation it is kept in, its own.
    pub session_id: String,
    /// The agent took it on: it counts as a turn, so it is not tried again.
    pub started: bool,
    /// The reply, or why there is none.
    pub reply: Result<String, String>,
}

impl AgentLink {
    /// Run `skill` by itself, in a conversation of its own. What asks for an
    /// approval is denied, and none of this device's targets are offered.
    pub async fn run_scheduled(&self, skill: &str) -> Result<Scheduled, String> {
        Ok(self.direct()?.run_scheduled(skill).await)
    }
}

impl Agent {
    async fn run_scheduled(&self, skill: &str) -> Scheduled {
        let session_id = Self::new_session();
        let input = format!("Scheduled: {skill}");
        let (tx, mut rx) = mpsc::channel(64);
        let deny = async {
            let mut run = None;
            while let Some(event) = rx.recv().await {
                match event {
                    TurnEvent::Started { run_id, .. } => run = Some(run_id),
                    TurnEvent::Approval { request_id, generation, .. } => {
                        let id = run.as_deref().unwrap_or_default();
                        let _ = self.answer_approval(id, request_id.as_deref(), generation, false).await;
                    }
                    _ => {}
                }
            }
            run.is_some()
        };
        // Owns `tx`, so `deny` ends with it.
        let (session, input) = (&session_id, &input);
        let turn = async move {
            self.run_in(session, true, input, Some(SCHEDULED_INSTRUCTIONS), &[], &Clock::local(), &tx).await
        };
        let (done, started) = tokio::join!(turn, deny);
        let reply = match done {
            TurnEvent::Done { status, text, .. } if status == "completed" && !text.trim().is_empty() => Ok(text),
            TurnEvent::Done { error: Some(error), .. } => Err(error),
            _ => Err(format!("{} gave no answer.", self.name)),
        };
        Scheduled { session_id, started, reply }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_voxagent, KEY, SIMPLE_REPLY};
    use crate::{hosted, AgentConfig};
    use chrono::FixedOffset;

    fn at(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }

    fn skill(id: &str, schedule: Option<&str>) -> SkillInfo {
        serde_json::from_value(serde_json::json!({"id": id, "name": id, "schedule": schedule})).unwrap()
    }

    #[test]
    fn a_weekday_morning_is_due_then_and_an_hour_after() {
        let cron = Cron::parse("0 8 * * 1-5").unwrap();
        // 2026-12-23 is a Wednesday.
        assert_eq!(cron.last_due(&at("2026-12-23T07:59:59-06:00")), None);
        let eight = Some(at("2026-12-23T08:00:00-06:00").to_utc());
        assert_eq!(cron.last_due(&at("2026-12-23T08:00:00-06:00")), eight);
        assert_eq!(cron.last_due(&at("2026-12-23T08:59:59-06:00")), eight);
        assert_eq!(cron.last_due(&at("2026-12-23T09:00:00-06:00")), None);
        assert_eq!(cron.last_due(&at("2026-12-26T08:00:00-06:00")), None, "a Saturday");
    }

    #[test]
    fn cron_lines_are_read_as_cron_reads_them() {
        let falls = |line: &str, when: &str| Cron::parse(line).unwrap().falls_on(&at(when));
        assert!(falls("*/15 9-17 * * *", "2026-12-23T09:45:00Z"));
        assert!(!falls("*/15 9-17 * * *", "2026-12-23T09:50:00Z"));
        assert!(falls("0 9 * * 7", "2026-12-27T09:00:00Z"), "7 is Sunday too");
        // A day of the month and a weekday: either one.
        assert!(falls("0 9 1 * 1", "2026-12-01T09:00:00Z"));
        assert!(falls("0 9 1 * 1", "2026-12-07T09:00:00Z"));
        assert!(!falls("0 9 1 * 1", "2026-12-08T09:00:00Z"));
        for bad in ["", "0 8 * *", "60 8 * * *", "0 8 * * MON", "0 8-6 * * *", "*/0 * * * *", "0 8 0 * *"] {
            assert_eq!(Cron::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_schedule_is_put_in_and_taken_out_of_a_skill() {
        let md = "---\nname: morning\ndescription: My day.\n---\nschedule: is a word here too.\n";
        let on = with_schedule(md, Some("0 8 * * 1-5")).unwrap();
        assert_eq!(
            on,
            "---\nname: morning\ndescription: My day.\nschedule: \"0 8 * * 1-5\"\n---\nschedule: is a word here too.\n"
        );
        assert!(with_schedule(&on, Some("30 7 * * *")).unwrap().contains("\nschedule: \"30 7 * * *\"\n---"));
        assert_eq!(with_schedule(&on, None).unwrap(), md);
        assert!(with_schedule("No frontmatter", None).is_err());
        assert!(with_schedule(md, Some("soon")).is_err());
    }

    #[test]
    fn a_skill_runs_once_and_at_most_hourly() {
        let mut skills = vec![skill("a", Some("0 8 * * *")), skill("b", None), skill("c", Some("* * * * *"))];
        skills.push(SkillInfo { enabled: false, ..skill("d", Some("0 8 * * *")) });
        let mut planner = Planner::default();
        let now = at("2026-12-23T08:20:00Z");
        planner.update(skills, now.to_utc());
        // The computer was turned on at 8:20: the 8:00 one still runs.
        let found = planner.due(&now);
        assert_eq!(found.iter().map(|(s, _)| s.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        for (s, when) in found {
            planner.started(&s.id, when);
        }
        assert!(planner.due(&at("2026-12-23T08:40:00Z")).is_empty());
        assert_eq!(planner.due(&at("2026-12-23T09:20:00Z")).len(), 1, "the every-minute one, an hour on");
        // The same after a restart.
        let mut again = Planner::new(planner.ran().clone());
        again.update(vec![skill("a", Some("0 8 * * *"))], now.to_utc());
        assert!(again.due(&at("2026-12-23T08:41:00Z")).is_empty());
        assert_eq!(again.due(&at("2026-12-24T08:00:00Z")).len(), 1);
    }

    #[test]
    fn a_time_already_past_when_it_was_set_waits_for_the_next() {
        let mut planner = Planner::default();
        planner.update(vec![skill("a", Some("0 8 * * *"))], at("2026-12-23T07:00:00Z").to_utc());
        planner.started("a", at("2026-12-23T08:00:00Z").to_utc());
        // Moved to 8:05 at 8:10, then to 8:15.
        planner.update(vec![skill("a", Some("5 8 * * *"))], at("2026-12-23T08:10:00Z").to_utc());
        assert!(planner.due(&at("2026-12-23T08:10:30Z")).is_empty());
        planner.update(vec![skill("a", Some("15 8 * * *"))], at("2026-12-23T08:11:00Z").to_utc());
        assert_eq!(planner.due(&at("2026-12-23T08:15:00Z")).len(), 1);
        // Turned on for this device at 8:16.
        planner.off(at("2026-12-23T08:16:00Z").to_utc());
        assert!(planner.due(&at("2026-12-23T08:17:00Z")).is_empty());
        assert_eq!(planner.due(&at("2026-12-24T08:15:00Z")).len(), 1);
    }

    #[test]
    fn a_run_that_could_not_start_is_tried_for_an_hour() {
        let mut planner = Planner::default();
        planner.update(vec![skill("a", Some("0 8 * * *"))], at("2026-12-23T07:00:00Z").to_utc());
        let eight = at("2026-12-23T08:00:00Z").to_utc();
        planner.started("a", eight);
        assert!(!planner.refused("a", eight, eight));
        assert!(planner.due(&at("2026-12-23T08:04:00Z")).is_empty());
        assert_eq!(planner.due(&at("2026-12-23T08:05:00Z")).len(), 1);
        planner.started("a", eight);
        assert!(planner.refused("a", eight, at("2026-12-23T08:55:00Z").to_utc()));
        assert!(planner.due(&at("2026-12-23T08:59:00Z")).is_empty());
    }

    async fn run(script: &'static str) -> (Scheduled, std::sync::Arc<crate::testing::Seen>) {
        let (url, seen) = fake_voxagent(script).await;
        let config = AgentConfig { kind: hosted::KIND.into(), url, api_key: KEY.into(), ..AgentConfig::default() };
        let agent = std::sync::Arc::new(Agent::prepare(&config).await.unwrap());
        let ran = AgentLink::Direct(agent.clone()).run_scheduled("morning-briefing").await.unwrap();
        assert!(!agent.end_conversation(), "the person's own conversation is left alone");
        (ran, seen)
    }

    #[tokio::test]
    async fn a_skills_schedule_is_saved_with_the_skill() {
        let (url, _) = fake_voxagent(SIMPLE_REPLY).await;
        let config = AgentConfig { kind: hosted::KIND.into(), url, api_key: KEY.into(), ..AgentConfig::default() };
        let agent = Agent::prepare(&config).await.unwrap();
        let saved = agent.save_skill(None, "---\nname: morning\ndescription: x\n---\nDo it.\n", None).await.unwrap();
        let on = agent.schedule_skill(&saved.id, Some("0 8 * * 1-5")).await.unwrap();
        assert_eq!(on.schedule.as_deref(), Some("0 8 * * 1-5"));
        assert_eq!(agent.schedule_skill(&saved.id, None).await.unwrap().schedule, None);
        assert_eq!(agent.skill(&saved.id).await.unwrap().skill_md, "---\nname: morning\ndescription: x\n---\nDo it.\n");
    }

    #[tokio::test]
    async fn a_scheduled_run_has_its_own_conversation() {
        let (ran, seen) = run(SIMPLE_REPLY).await;
        assert!(ran.started && ran.reply.is_ok());
        let body = seen.runs.lock().unwrap()[0].clone();
        assert_eq!(body["input"], "Scheduled: morning-briefing");
        assert_eq!(body["session_id"], ran.session_id.as_str());
        assert!(body["instructions"].as_str().unwrap().contains("Nobody is there"));
        assert!(body.get("local_targets").is_none());
    }

    #[tokio::test]
    async fn what_needs_an_approval_is_denied() {
        let script =
            "data: {\"event\":\"approval.request\",\"request_id\":\"r1\",\"command\":\"x\",\"description\":\"y\"}\n\n\
                      data: {\"event\":\"run.completed\",\"output\":\"Done.\"}\n\n";
        let (ran, seen) = run(script).await;
        assert_eq!(ran.reply.as_deref(), Ok("Done."));
        let controls = seen.controls.lock().unwrap().clone();
        assert_eq!(controls[0].0, "approval");
        assert_eq!(controls[0].1["choice"], "deny");
    }
}
