use std::{collections::HashMap, sync::Arc};

use tokio::sync::RwLock;
use tracing::{error, info};

use crate::{
    models::{DeliveryResult, DeliveryType, OutputTarget, SpokenWords},
    targets::{build_target, notify_command_trigger, parse_voice_command, DeliveryTarget, InjectTarget},
};

/// Between a routine's commands, so that each has begun before the next.
const STEP_PAUSE: std::time::Duration = std::time::Duration::from_millis(400);

pub struct OutputTargetRouter {
    targets: Arc<RwLock<HashMap<String, Box<dyn DeliveryTarget>>>>,
    configs: Arc<RwLock<Vec<OutputTarget>>>,
}

impl OutputTargetRouter {
    pub fn new(targets: Vec<OutputTarget>) -> Self {
        let configs = Arc::new(RwLock::new(targets.clone()));
        let map = targets.into_iter().map(|t| (t.id.clone(), build_target(t))).collect();
        Self { targets: Arc::new(RwLock::new(map)), configs }
    }

    /// Deliver text to the named target. Returns the result, or an error
    /// result if the target id is unknown.
    pub async fn deliver(&self, target_id: &str, text: &str) -> DeliveryResult {
        let configs_guard = self.configs.read().await;
        let target_config = configs_guard.iter().find(|t| t.id == target_id).cloned();

        if let Some(cfg) = target_config.as_ref().filter(|t| t.delivery == DeliveryType::Routine) {
            drop(configs_guard);
            return self.run_routine(cfg).await;
        }
        if let Some(ref cfg) = target_config {
            if cfg.delivery == DeliveryType::Command {
                info!(
                    from_target = target_id,
                    words = text.split_whitespace().count(),
                    command_template = ?cfg.command,
                    "Activating Voice Command Router target"
                );
                if let Some(parsed) = parse_voice_command(text, &configs_guard) {
                    info!(
                        from_target = target_id,
                        matched_target = %parsed.matched_target_id,
                        payload_words = parsed.payload.split_whitespace().count(),
                        "Voice command parsed and rerouted"
                    );
                    let matched_id = parsed.matched_target_id.clone();
                    let payload = parsed.payload;
                    let matched_label = configs_guard
                        .iter()
                        .find(|t| t.id == matched_id)
                        .map(|t| if t.label.is_empty() { t.id.clone() } else { t.label.clone() })
                        .unwrap_or_else(|| matched_id.clone());
                    notify_command_trigger(&matched_label, &payload);
                    drop(configs_guard);
                    return Box::pin(self.deliver(&matched_id, &payload)).await;
                } else {
                    info!(
                        from_target = target_id,
                        words = text.split_whitespace().count(),
                        "Voice command trigger not matched; falling back to direct text injection"
                    );
                    drop(configs_guard);
                    let inject_target = InjectTarget(cfg.clone());
                    return inject_target.deliver(text).await;
                }
            } else if let Some(parsed) = parse_voice_command(text, &configs_guard) {
                info!(
                    from_target = target_id,
                    matched_target = %parsed.matched_target_id,
                    payload_words = parsed.payload.split_whitespace().count(),
                    "Voice command trigger detected and rerouted"
                );
                let matched_id = parsed.matched_target_id.clone();
                let payload = parsed.payload;
                let matched_label = configs_guard
                    .iter()
                    .find(|t| t.id == matched_id)
                    .map(|t| if t.label.is_empty() { t.id.clone() } else { t.label.clone() })
                    .unwrap_or_else(|| matched_id.clone());
                notify_command_trigger(&matched_label, &payload);
                drop(configs_guard);
                return Box::pin(self.deliver(&matched_id, &payload)).await;
            }
        }
        drop(configs_guard);

        let guard = self.targets.read().await;
        match guard.get(target_id) {
            Some(target) => {
                let result = target.deliver(text).await;
                if !result.success {
                    error!(
                        target_id,
                        error = ?result.error,
                        "Delivery failed"
                    );
                } else {
                    info!(target_id, bytes = text.len(), "Delivered");
                }
                result
            }
            None => {
                error!(target_id, "Unknown target");
                DeliveryResult::err(format!("Unknown target: {target_id}"))
            }
        }
    }

    /// Deliver text directly to the named target without re-evaluating voice commands.
    /// Used when voice command resolution and S1-mini post-processing have already
    /// resolved the destination and processed the remaining payload.
    pub async fn deliver_direct(&self, target_id: &str, text: &str) -> DeliveryResult {
        let configs_guard = self.configs.read().await;
        let target_config = configs_guard.iter().find(|t| t.id == target_id).cloned();
        drop(configs_guard);

        if let Some(cfg) = target_config {
            if cfg.delivery == DeliveryType::Command {
                let inject_target = InjectTarget(cfg);
                return inject_target.deliver(text).await;
            }
            if cfg.delivery == DeliveryType::Routine {
                return self.run_routine(&cfg).await;
            }
        }
        self.deliver_to(target_id, text).await
    }

    /// Run a routine's commands in order. One that fails doesn't stop the
    /// rest; the result says which did.
    async fn run_routine(&self, routine: &OutputTarget) -> DeliveryResult {
        if routine.steps.is_empty() {
            return DeliveryResult::err("This routine has no commands in it yet.");
        }
        let mut problems = Vec::new();
        for (i, step) in routine.steps.iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(STEP_PAUSE).await;
            }
            let found = self.configs.read().await.iter().find(|t| t.id == step.target).cloned();
            let problem = match found {
                None => Some(format!("the command “{}” no longer exists", step.target)),
                Some(t) if matches!(t.delivery, DeliveryType::Routine | DeliveryType::Command) => {
                    Some(format!("“{}” can't be part of a routine", t.label))
                }
                Some(t) if t.words == SpokenWords::Required && step.text.trim().is_empty() => {
                    Some(format!("“{}” needs words, and the routine gives it none", t.label))
                }
                Some(t) => {
                    let result = self.deliver_to(&t.id, &step.text).await;
                    (!result.success)
                        .then(|| format!("{}: {}", t.label, result.error.as_deref().unwrap_or("it gave no reason")))
                }
            };
            problems.extend(problem);
        }
        if problems.is_empty() {
            DeliveryResult::ok(String::new())
        } else {
            DeliveryResult::err(problems.join("; "))
        }
    }

    /// Hand `text` to a target as it is.
    async fn deliver_to(&self, target_id: &str, text: &str) -> DeliveryResult {
        let guard = self.targets.read().await;
        match guard.get(target_id) {
            Some(target) => {
                let result = target.deliver(text).await;
                if !result.success {
                    error!(target_id, error = ?result.error, "Delivery failed");
                } else {
                    info!(target_id, bytes = text.len(), "Delivered");
                }
                result
            }
            None => {
                error!(target_id, "Unknown target");
                DeliveryResult::err(format!("Unknown target: {target_id}"))
            }
        }
    }

    /// Hot-reload: replace all targets atomically.
    pub async fn reload(&self, targets: Vec<OutputTarget>) {
        let map: HashMap<_, _> = targets.iter().cloned().map(|t| (t.id.clone(), build_target(t))).collect();
        let mut configs_guard = self.configs.write().await;
        *configs_guard = targets;
        let mut guard = self.targets.write().await;
        *guard = map;
        info!("Router reloaded ({} targets)", guard.len());
    }

    /// Each target's id and label, in configured order.
    pub async fn target_labels(&self) -> Vec<(String, String)> {
        self.configs.read().await.iter().map(|t| (t.id.clone(), t.label.clone())).collect()
    }

    pub async fn target_ids(&self) -> Vec<String> {
        self.targets.read().await.keys().cloned().collect()
    }
}
