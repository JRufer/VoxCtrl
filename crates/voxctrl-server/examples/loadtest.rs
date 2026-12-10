//! Load test for a running voxctrl-server: many simulated people dictating
//! (and optionally listening to spoken replies) at once.
//!
//! ```text
//! cargo run --release -p voxctrl-server --no-default-features --example loadtest -- \
//!     --url http://127.0.0.1:8787 --key vx_… --users 5,10,20,40 --step-secs 60 --think 20
//! ```
//!
//! Each simulated person, over and over: waits a random "thinking" time
//! (exponential, mean `--think` seconds), then sends one dictation (the WAV
//! given by `--audio`, default the 5.6 s clip in voxctrl-inference/assets) and
//! waits for the text. With `--speech-every N`, every Nth turn also asks for
//! a spoken reply (`/v1/audio/speech`, `--speech-text`).
//!
//! For each step of `--users` it prints what came back: how many were
//! answered, refused (503 busy, 429 per-key) or failed, latency percentiles
//! and throughput. At the end it names the largest step that kept p95
//! latency under `--target-p95` seconds with under 1% refused, which is the
//! number of people one box serves at that usage pattern.
//!
//! `--keys a,b,c` spreads the simulated people over several keys (per-user
//! keys from the admin API), so the per-key queue limit applies as it would
//! in real use. Without it every person uses `--key`, with a client id each.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct Args {
    url: String,
    keys: Vec<String>,
    users: Vec<usize>,
    step_secs: u64,
    think: f64,
    audio: std::path::PathBuf,
    speech_every: u64,
    speech_text: String,
    target_p95: f64,
    insecure: bool,
}

fn usage() -> ! {
    eprintln!(
        "usage: loadtest --url URL [--key KEY | --keys K1,K2,…] [--users 5,10,20] [--step-secs 60] \
         [--think 20] [--audio clip.wav] [--speech-every 0] [--speech-text TEXT] [--target-p95 2.0] [--insecure]"
    );
    std::process::exit(2)
}

fn parse_args() -> Args {
    let mut args = Args {
        url: String::new(),
        keys: Vec::new(),
        users: vec![1, 2, 4, 8, 16],
        step_secs: 60,
        think: 20.0,
        audio: concat!(env!("CARGO_MANIFEST_DIR"), "/../voxctrl-inference/assets/bench_speech.wav").into(),
        speech_every: 0,
        speech_text: "Sure. I've added that to your list, and I'll remind you about it tomorrow morning.".into(),
        target_p95: 2.0,
        insecure: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().unwrap_or_else(|| usage());
        match arg.as_str() {
            "--url" => args.url = value().trim_end_matches('/').trim_end_matches("/v1").to_string(),
            "--key" => args.keys = vec![value()],
            "--keys" => {
                args.keys = value().split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect()
            }
            "--users" => {
                args.users = value().split(',').map(|n| n.trim().parse().unwrap_or_else(|_| usage())).collect()
            }
            "--step-secs" => args.step_secs = value().parse().unwrap_or_else(|_| usage()),
            "--think" => args.think = value().parse().unwrap_or_else(|_| usage()),
            "--audio" => args.audio = value().into(),
            "--speech-every" => args.speech_every = value().parse().unwrap_or_else(|_| usage()),
            "--speech-text" => args.speech_text = value(),
            "--target-p95" => args.target_p95 = value().parse().unwrap_or_else(|_| usage()),
            "--insecure" => args.insecure = true,
            _ => usage(),
        }
    }
    if args.url.is_empty() {
        usage();
    }
    if args.keys.is_empty() {
        args.keys.push(std::env::var("VOXCTRL_API_KEY").unwrap_or_default());
    }
    args
}

/// What one step of the test saw, for one kind of request.
#[derive(Default)]
struct Tally {
    ok: Vec<f64>,
    busy: u64,
    key_busy: u64,
    failed: u64,
    /// Seconds of audio transcribed.
    audio_secs: f64,
}

#[derive(Default)]
struct Step {
    dictation: Tally,
    speech: Tally,
}

/// A small, seedable random source: no extra dependency for a test tool.
struct Rng(u64);

impl Rng {
    fn next_f64(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Exponentially distributed, with this mean: arrivals of independent people.
    fn exp(&mut self, mean: f64) -> f64 {
        -mean * (1.0 - self.next_f64()).max(1e-9).ln()
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i]
}

async fn person(
    n: usize,
    args: Arc<Args>,
    client: reqwest::Client,
    wav: Arc<Vec<u8>>,
    audio_secs: f64,
    until: Instant,
    step: Arc<Mutex<Step>>,
) {
    let key = &args.keys[n % args.keys.len()];
    let client_id = format!("{:016x}", 0x10ad_7e57_0000_0000u64 + n as u64);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (n as u64 + 1).wrapping_mul(0x2545_F491_4F6C_DD1D));
    // Spread the first requests over one thinking time, as real people do.
    tokio::time::sleep(Duration::from_secs_f64(rng.next_f64() * args.think)).await;
    let mut turn = 0u64;
    while Instant::now() < until {
        turn += 1;
        let form = reqwest::multipart::Form::new()
            .part(
                "file",
                reqwest::multipart::Part::bytes(wav.as_ref().clone()).file_name("a.wav").mime_str("audio/wav").unwrap(),
            )
            .text("response_format", "json");
        let started = Instant::now();
        let res = client
            .post(format!("{}/v1/audio/transcriptions", args.url))
            .bearer_auth(key)
            .header("X-VoxCtrl-Client", &client_id)
            .multipart(form)
            .send()
            .await;
        let took = started.elapsed().as_secs_f64();
        record(&step, |s| &mut s.dictation, res, took, audio_secs).await;

        if args.speech_every > 0 && turn.is_multiple_of(args.speech_every) && Instant::now() < until {
            let started = Instant::now();
            let res = client
                .post(format!("{}/v1/audio/speech", args.url))
                .bearer_auth(key)
                .header("X-VoxCtrl-Client", &client_id)
                .json(&serde_json::json!({ "model": "tts-1", "voice": "alloy", "input": args.speech_text }))
                .send()
                .await;
            let took = started.elapsed().as_secs_f64();
            record(&step, |s| &mut s.speech, res, took, 0.0).await;
        }
        let think = rng.exp(args.think);
        let left = until.saturating_duration_since(Instant::now());
        tokio::time::sleep(Duration::from_secs_f64(think).min(left)).await;
    }
}

async fn record(
    step: &Mutex<Step>,
    pick: fn(&mut Step) -> &mut Tally,
    res: reqwest::Result<reqwest::Response>,
    took: f64,
    audio_secs: f64,
) {
    let status = match res {
        Ok(res) => {
            let status = res.status().as_u16();
            // Read the body, so the time counted includes it.
            let _ = res.bytes().await;
            status
        }
        Err(_) => 0,
    };
    let mut step = step.lock().unwrap();
    let tally = pick(&mut step);
    match status {
        200 => {
            tally.ok.push(took);
            tally.audio_secs += audio_secs;
        }
        503 => tally.busy += 1,
        429 => tally.key_busy += 1,
        _ => tally.failed += 1,
    }
}

fn wav_seconds(wav: &[u8]) -> f64 {
    // A plain 44-byte header: good enough for the clips this is run with.
    let rate = u32::from_le_bytes(wav[24..28].try_into().unwrap()) as f64;
    let channels = u16::from_le_bytes(wav[22..24].try_into().unwrap()) as f64;
    let bits = u16::from_le_bytes(wav[34..36].try_into().unwrap()) as f64;
    (wav.len().saturating_sub(44)) as f64 / (rate * channels * bits / 8.0)
}

fn line(name: &str, tally: &mut Tally, secs: f64) -> (f64, f64) {
    tally.ok.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let total = tally.ok.len() as u64 + tally.busy + tally.key_busy + tally.failed;
    let refused = if total == 0 { 0.0 } else { (tally.busy + tally.key_busy + tally.failed) as f64 / total as f64 };
    let p95 = percentile(&tally.ok, 0.95);
    println!(
        "    {name:<10} sent {total:>5}  ok {:>5}  503 {:>4}  429 {:>4}  err {:>3}  \
         p50 {:>6.2}s  p95 {:>6.2}s  p99 {:>6.2}s  {:>5.2}/s{}",
        tally.ok.len(),
        tally.busy,
        tally.key_busy,
        tally.failed,
        percentile(&tally.ok, 0.5),
        p95,
        percentile(&tally.ok, 0.99),
        tally.ok.len() as f64 / secs,
        if tally.audio_secs > 0.0 { format!("  {:.1}x real time", tally.audio_secs / secs) } else { String::new() }
    );
    (p95, refused)
}

static STEP_NO: AtomicU64 = AtomicU64::new(0);

#[tokio::main]
async fn main() {
    let args = Arc::new(parse_args());
    let wav = Arc::new(std::fs::read(&args.audio).unwrap_or_else(|e| {
        eprintln!("Could not read {}: {e}", args.audio.display());
        std::process::exit(1)
    }));
    let audio_secs = wav_seconds(&wav);
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(args.insecure)
        .pool_max_idle_per_host(1024)
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap();

    let health = client.get(format!("{}/health", args.url)).send().await;
    match health {
        Ok(res) => println!("Server: {}", res.text().await.unwrap_or_default()),
        Err(e) => {
            eprintln!("The server at {} did not answer: {e}", args.url);
            std::process::exit(1)
        }
    }
    println!(
        "Each person: one {audio_secs:.1} s dictation every ~{:.0} s{}; {} s per step; {} key(s)\n",
        args.think,
        if args.speech_every > 0 {
            format!(", a spoken reply every {} turns", args.speech_every)
        } else {
            String::new()
        },
        args.step_secs,
        args.keys.len()
    );

    let mut best: Option<usize> = None;
    for &users in &args.users {
        let n = STEP_NO.fetch_add(1, Ordering::Relaxed);
        let step = Arc::new(Mutex::new(Step::default()));
        let until = Instant::now() + Duration::from_secs(args.step_secs);
        let started = Instant::now();
        let people: Vec<_> = (0..users)
            .map(|i| {
                tokio::spawn(person(
                    i + (n as usize) * 100_000,
                    args.clone(),
                    client.clone(),
                    wav.clone(),
                    audio_secs,
                    until,
                    step.clone(),
                ))
            })
            .collect();
        for p in people {
            let _ = p.await;
        }
        let secs = started.elapsed().as_secs_f64();
        let mut step = Arc::try_unwrap(step).ok().unwrap().into_inner().unwrap();
        println!("{users} people ({secs:.0} s):");
        let (p95, refused) = line("dictation", &mut step.dictation, secs);
        let mut ok = p95 <= args.target_p95 && refused < 0.01;
        if args.speech_every > 0 {
            let (_, speech_refused) = line("speech", &mut step.speech, secs);
            ok &= speech_refused < 0.01;
        }
        if ok {
            best = Some(best.map_or(users, |b| b.max(users)));
        }
    }
    println!();
    match best {
        Some(users) => println!(
            "Largest step within target (p95 <= {:.1} s, < 1% refused): {users} people, each dictating every ~{:.0} s.",
            args.target_p95, args.think
        ),
        None => println!("No step stayed within target (p95 <= {:.1} s, < 1% refused).", args.target_p95),
    }
}
