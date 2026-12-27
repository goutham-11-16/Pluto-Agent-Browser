//! Teach / Learn Mode & Workflow Replay Engine (`.pluto-flow.json`).
//!
//! Lets a human *demonstrate* a repeatable workflow inside Pluto once (clicks, navigation,
//! inputs parameterized with `{{variables}}`, wait conditions, assertions), save it as a
//! clean declarative `.pluto-flow.json` file (or import a simplified JSON/Playwright trace),
//! and replay it deterministically & fast.
//!
//! Safety & Compliance Design:
//! - Never stores raw passwords, OTPs, CVVs, or payment secrets during recording.
//! - Automatically inserts `pause_for_human` checkpoints on login, OTP/2FA, CAPTCHA /
//!   "verify you are human" gates, and payment submission — Pluto hands control to the
//!   human instead of attempting to spoof identity or bypass bot checks.
//! - Enforces `allowed_domains` and `max_steps` budgets (matching `browser-use` guardrails).

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use pluto_core::{PlutoEngine, ThreatLevel, json_escape, pluto_protection, pluto_shields};

use crate::snapshot::{is_human_gate_label, is_sensitive_label};

/// Kind of declarative workflow step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepKind {
    Navigate,
    Click,
    Type,
    Select,
    PressKey,
    WaitFor,
    AssertText,
    PauseForHuman,
}

impl StepKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Navigate => "navigate",
            Self::Click => "click",
            Self::Type => "type",
            Self::Select => "select",
            Self::PressKey => "press_key",
            Self::WaitFor => "wait_for",
            Self::AssertText => "assert_text",
            Self::PauseForHuman => "pause_for_human",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "navigate" | "goto" | "open" => Self::Navigate,
            "click" | "tap" => Self::Click,
            "type" | "fill" | "input" => Self::Type,
            "select" | "choose" => Self::Select,
            "press_key" | "press" | "key" => Self::PressKey,
            "wait_for" | "wait" => Self::WaitFor,
            "assert_text" | "assert" => Self::AssertText,
            "pause_for_human" | "human" | "pause" => Self::PauseForHuman,
            _ => Self::Click,
        }
    }
}

/// Single step in a taught Pluto workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowStep {
    pub kind: StepKind,
    pub target: String,
    pub value: Option<String>,
    pub label: String,
    pub sensitive: bool,
    pub pause_reason: Option<String>,
    pub wait_ms: u32,
}

impl FlowStep {
    pub fn to_json(&self) -> String {
        let val = match &self.value {
            Some(_) if self.sensitive => "\"[REDACTED]\"".to_string(),
            Some(v) => format!("\"{}\"", json_escape(v)),
            None => "null".to_string(),
        };
        let reason = match &self.pause_reason {
            Some(r) => format!("\"{}\"", json_escape(r)),
            None => "null".to_string(),
        };
        format!(
            "{{\"kind\":\"{}\",\"target\":\"{}\",\"value\":{val},\"label\":\"{}\",\"sensitive\":{},\"pauseReason\":{reason},\"waitMs\":{}}}",
            self.kind.as_str(),
            json_escape(&self.target),
            json_escape(&self.label),
            self.sensitive,
            self.wait_ms
        )
    }
}

/// Saved `.pluto-flow.json` workflow taught by a human or imported from a trace file.
#[derive(Clone, Debug)]
pub struct Workflow {
    pub name: String,
    pub description: String,
    pub start_url: String,
    pub allowed_domains: Vec<String>,
    pub max_steps: usize,
    pub steps: Vec<FlowStep>,
    pub created_at: u64,
}

impl Workflow {
    pub fn new(name: impl Into<String>, start_url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: "Human-taught Pluto workflow".to_string(),
            start_url: start_url.into(),
            allowed_domains: Vec::new(),
            max_steps: 50,
            steps: Vec::new(),
            created_at: unix_now(),
        }
    }

    pub fn to_json(&self) -> String {
        let domains: Vec<String> = self
            .allowed_domains
            .iter()
            .map(|d| format!("\"{}\"", json_escape(d)))
            .collect();
        let steps: Vec<String> = self.steps.iter().map(FlowStep::to_json).collect();
        format!(
            concat!(
                "{{\"format\":\"pluto-flow/v1\",\"name\":\"{}\",\"description\":\"{}\",",
                "\"startUrl\":\"{}\",\"allowedDomains\":[{}],\"maxSteps\":{},",
                "\"createdAt\":{},\"steps\":[{}]}}"
            ),
            json_escape(&self.name),
            json_escape(&self.description),
            json_escape(&self.start_url),
            domains.join(","),
            self.max_steps,
            self.created_at,
            steps.join(",")
        )
    }

    /// Check whether navigating to `url` stays inside the workflow's domain allowlist.
    pub fn is_domain_allowed(&self, url: &str) -> bool {
        if self.allowed_domains.is_empty() || url.starts_with("pluto://") {
            return true;
        }
        let host = pluto_shields::extract_host(url);
        self.allowed_domains
            .iter()
            .any(|d| pluto_shields::host_matches(&host, &d.to_ascii_lowercase()))
    }
}

/// Live "Teach Mode" recorder that converts human actions into clean, secret-safe steps.
#[derive(Clone, Debug, Default)]
pub struct TeachRecorder {
    pub active: bool,
    pub draft: Option<Workflow>,
}

impl TeachRecorder {
    pub fn start(&mut self, name: &str, start_url: &str, allowed_domains: Vec<String>) {
        let mut wf = Workflow::new(
            if name.trim().is_empty() { "Untitled Flow" } else { name.trim() },
            if start_url.trim().is_empty() { "pluto://newtab" } else { start_url.trim() },
        );
        wf.allowed_domains = allowed_domains;
        self.draft = Some(wf);
        self.active = true;
    }

    /// Record a user interaction; automatically masks secrets & inserts human handoff checkpoints.
    pub fn record(&mut self, mut step: FlowStep) -> Result<usize, String> {
        if !self.active {
            return Err("teach mode is not active".to_string());
        }
        let wf = self.draft.as_mut().ok_or_else(|| "no active workflow draft".to_string())?;

        // Automatically redact secret inputs (passwords, OTPs, CVVs, PINs).
        let is_secret = step.sensitive
            || is_sensitive_label(&step.label)
            || is_sensitive_label(&step.target);
        if is_secret && step.kind == StepKind::Type {
            step.sensitive = true;
            step.value = Some(format!("{{{{{}}}}}", slug(&step.label)));
            wf.steps.push(FlowStep {
                kind: StepKind::PauseForHuman,
                target: step.target.clone(),
                value: None,
                label: format!("Human entry required: {}", step.label),
                sensitive: true,
                pause_reason: Some("sensitive_input".to_string()),
                wait_ms: 0,
            });
        }

        // Automatically pause before CAPTCHA, 2FA, or payment confirmation actions.
        if step.kind != StepKind::PauseForHuman
            && (is_human_gate_label(&step.label) || is_human_gate_label(&step.target))
        {
            wf.steps.push(FlowStep {
                kind: StepKind::PauseForHuman,
                target: step.target.clone(),
                value: None,
                label: format!("Pause for human review: {}", step.label),
                sensitive: false,
                pause_reason: Some("human_verification_or_payment".to_string()),
                wait_ms: 0,
            });
        }

        // Coalesce consecutive typing into the same field so flows stay crisp.
        if step.kind == StepKind::Type
            && !step.sensitive
            && let Some(last) = wf.steps.last_mut()
            && last.kind == StepKind::Type
            && last.target == step.target
        {
            last.value = step.value;
            return Ok(wf.steps.len());
        }

        wf.steps.push(step);
        Ok(wf.steps.len())
    }

    pub fn add_human_checkpoint(&mut self, reason: &str, label: &str) -> Result<usize, String> {
        self.record(FlowStep {
            kind: StepKind::PauseForHuman,
            target: "human".to_string(),
            value: None,
            label: if label.trim().is_empty() {
                format!("Complete {reason} manually, then press Resume")
            } else {
                label.trim().to_string()
            },
            sensitive: false,
            pause_reason: Some(reason.trim().to_string()),
            wait_ms: 0,
        })
    }

    pub fn stop(&mut self) -> Option<Workflow> {
        self.active = false;
        self.draft.take()
    }
}

/// Structured action execution log entry (`browser-use` `ActionResult` parity).
#[derive(Clone, Debug)]
pub struct ActionResult {
    pub step_index: usize,
    pub ok: bool,
    pub paused_for_human: bool,
    pub extracted_content: String,
    pub error: Option<String>,
}

impl ActionResult {
    pub fn to_json(&self) -> String {
        let err = match &self.error {
            Some(e) => format!("\"{}\"", json_escape(e)),
            None => "null".to_string(),
        };
        format!(
            "{{\"stepIndex\":{},\"ok\":{},\"pausedForHuman\":{},\"extractedContent\":\"{}\",\"error\":{err}}}",
            self.step_index,
            self.ok,
            self.paused_for_human,
            json_escape(&self.extracted_content)
        )
    }
}

/// Outcome of running a workflow through `run_workflow`.
#[derive(Clone, Debug)]
pub struct RunReport {
    pub status: &'static str, // "completed" | "paused_for_human" | "stopped"
    pub paused_reason: Option<String>,
    pub next_step_index: usize,
    pub results: Vec<ActionResult>,
}

impl RunReport {
    pub fn to_json(&self) -> String {
        let reason = match &self.paused_reason {
            Some(r) => format!("\"{}\"", json_escape(r)),
            None => "null".to_string(),
        };
        let results: Vec<String> = self.results.iter().map(ActionResult::to_json).collect();
        format!(
            "{{\"status\":\"{}\",\"pausedReason\":{reason},\"nextStepIndex\":{},\"results\":[{}]}}",
            self.status,
            self.next_step_index,
            results.join(",")
        )
    }
}

/// Execute a workflow starting at `start_index`, interpolating `{{vars}}` cleanly.
/// Stops cleanly on domain violations, max step limits, dangerous URLs, or human checkpoints.
pub fn run_workflow(
    engine: &mut PlutoEngine,
    workflow: &Workflow,
    vars: &BTreeMap<String, String>,
    start_index: usize,
) -> RunReport {
    let mut results = Vec::new();
    let max_steps = workflow.max_steps.min(200);
    for (offset, step) in workflow.steps.iter().enumerate().skip(start_index) {
        if offset >= max_steps {
            results.push(ActionResult {
                step_index: offset,
                ok: false,
                paused_for_human: false,
                extracted_content: String::new(),
                error: Some(format!("step limit ({max_steps}) reached")),
            });
            return RunReport {
                status: "stopped",
                paused_reason: None,
                next_step_index: offset,
                results,
            };
        }

        if step.kind == StepKind::PauseForHuman {
            let reason = step
                .pause_reason
                .clone()
                .unwrap_or_else(|| "human_checkpoint".to_string());
            results.push(ActionResult {
                step_index: offset,
                ok: true,
                paused_for_human: true,
                extracted_content: format!("Paused for human ({reason}): {}", step.label),
                error: None,
            });
            return RunReport {
                status: "paused_for_human",
                paused_reason: Some(reason),
                next_step_index: offset + 1,
                results,
            };
        }

        if step.kind == StepKind::Navigate {
            let target = interpolate_url(&step.target, vars);
            let resolved = engine.resolve_omnibox(&target);
            if !workflow.is_domain_allowed(&resolved) {
                results.push(ActionResult {
                    step_index: offset,
                    ok: false,
                    paused_for_human: false,
                    extracted_content: String::new(),
                    error: Some(format!("blocked navigation outside allowed_domains: {resolved}")),
                });
                return RunReport {
                    status: "stopped",
                    paused_reason: None,
                    next_step_index: offset,
                    results,
                };
            }
            let insp = engine.navigate_tab(engine.active_tab_id, &resolved);
            if insp.threat == ThreatLevel::Blocked {
                results.push(ActionResult {
                    step_index: offset,
                    ok: false,
                    paused_for_human: false,
                    extracted_content: String::new(),
                    error: insp.reason,
                });
                return RunReport {
                    status: "stopped",
                    paused_reason: None,
                    next_step_index: offset,
                    results,
                };
            }
            let checked = pluto_protection::inspect_url(&insp.sanitized_url, engine.settings.protection);
            results.push(ActionResult {
                step_index: offset,
                ok: true,
                paused_for_human: false,
                extracted_content: format!("navigated -> {}", checked.sanitized_url),
                error: None,
            });
            continue;
        }

        // Check non-navigate interactions for unannotated human gates.
        if is_human_gate_label(&step.label) || is_human_gate_label(&step.target) {
            results.push(ActionResult {
                step_index: offset,
                ok: true,
                paused_for_human: true,
                extracted_content: format!("Auto-paused at human verification/payment step: {}", step.label),
                error: None,
            });
            return RunReport {
                status: "paused_for_human",
                paused_reason: Some("auto_human_gate".to_string()),
                next_step_index: offset + 1,
                results,
            };
        }

        let val_desc = match &step.value {
            Some(_) if step.sensitive => "[REDACTED]".to_string(),
            Some(v) => interpolate(v, vars),
            None => String::new(),
        };
        results.push(ActionResult {
            step_index: offset,
            ok: true,
            paused_for_human: false,
            extracted_content: if val_desc.is_empty() {
                format!("{} {}", step.kind.as_str(), step.target)
            } else {
                format!("{} {} = \"{}\"", step.kind.as_str(), step.target, val_desc)
            },
            error: None,
        });
    }

    RunReport {
        status: "completed",
        paused_reason: None,
        next_step_index: workflow.steps.len(),
        results,
    }
}

/// Replace `{{var}}` placeholders using `vars`.
pub fn interpolate(template: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = template.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

/// Replace `{{var}}` placeholders inside URLs, percent-encoding spaces and reserved chars.
pub fn interpolate_url(template: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = template.to_string();
    for (k, v) in vars {
        let mut enc = String::with_capacity(v.len());
        for b in v.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                enc.push(b as char);
            } else if b == b' ' {
                enc.push('+');
            } else {
                enc.push_str(&format!("%{b:02X}"));
            }
        }
        out = out.replace(&format!("{{{{{k}}}}}"), &enc);
    }
    out
}

fn slug(s: &str) -> String {
    let cleaned: String = s
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "secret_input".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
