use crate::keychain;
use futures_util::future::{AbortHandle, AbortRegistration, Abortable};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use tauri::Emitter;

pub struct ApiClient(pub Client);

/// Abort handles of the requests that are still running, keyed by the request
/// id the frontend assigns. Closing the response window cancels through here.
#[derive(Default)]
pub struct Requests(Mutex<RequestTable>);

#[derive(Default)]
struct RequestTable {
    running: HashMap<u64, AbortHandle>,
    /// Ids cancelled before their command got to register (window closed
    /// right after submit). Such a request never starts.
    cancelled_early: HashSet<u64>,
}

impl RequestTable {
    /// Registers a request. `None` when it was already cancelled.
    fn start(&mut self, id: u64) -> Option<AbortRegistration> {
        if self.cancelled_early.remove(&id) {
            return None;
        }
        let (handle, registration) = AbortHandle::new_pair();
        self.running.insert(id, handle);
        Some(registration)
    }

    fn finish(&mut self, id: u64) {
        self.running.remove(&id);
    }

    /// Aborts a running request. Returns false when it was not running.
    fn cancel(&mut self, id: u64) -> bool {
        if let Some(handle) = self.running.remove(&id) {
            handle.abort();
            return true;
        }
        // Usually a request that just finished; keep the set from growing.
        if self.cancelled_early.len() >= 64 {
            self.cancelled_early.clear();
        }
        self.cancelled_early.insert(id);
        false
    }
}

impl Requests {
    fn table(&self) -> std::sync::MutexGuard<'_, RequestTable> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Why a request ended without a finished answer: a stable `code` for the
/// frontend plus one plain-English sentence for the checkpoint card.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ApiFailure {
    pub code: &'static str,
    pub message: String,
}

impl ApiFailure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChunkPayload<'a> {
    request_id: u64,
    text: &'a str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DonePayload {
    request_id: u64,
    /// What the finished answer cost. None when the stream reported no usage.
    receipt: Option<Receipt>,
}

/// List prices in USD per million tokens (input, output).
/// Source: Anthropic model table (platform.claude.com/docs/en/about-claude/pricing),
/// as of 2026-10-06. Cache reads bill at 0.1x input, cache writes (5-minute
/// TTL) at 1.25x input (prompt-caching docs, checked 2026-11-04 for Sonnet 5
/// and Opus 5).
/// A model missing here gets tokens only, never a guessed price.
const PRICES_PER_MTOK: &[(&str, f64, f64)] = &[
    ("claude-sonnet-5", 2.0, 10.0),
    ("claude-sonnet-5-5", 2.0, 10.0),
    ("claude-opus-5", 5.0, 25.0),
    ("claude-opus-5-5", 4.0, 20.0),
    ("claude-opus-4-8", 5.0, 25.0),
    ("claude-opus-4-7", 5.0, 25.0),
    ("claude-opus-4-6", 5.0, 25.0),
    ("claude-sonnet-4-6", 3.0, 15.0),
    ("claude-haiku-4-5", 1.0, 5.0),
];
const CACHE_READ_FACTOR: f64 = 0.1;
const CACHE_WRITE_FACTOR: f64 = 1.25;

/// (input, output) USD per million tokens for an exact model id. A dated
/// snapshot id (`claude-haiku-4-5-20251001`) prices as its alias; prefixes do
/// not match, so `claude-opus-5-5` never falls back to `claude-opus-5`.
fn price_per_mtok(model: &str) -> Option<(f64, f64)> {
    let alias = match model.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => model,
    };
    PRICES_PER_MTOK
        .iter()
        .find(|(id, _, _)| *id == alias)
        .map(|&(_, input, output)| (input, output))
}

/// Token counts and model of one streamed answer, as the API reported them.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    /// The model that actually answered (`message_start.message.model`, or
    /// the target of a server-side fallback), not the Fast/Deep toggle.
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Estimated USD at list prices; None for a model without a known price.
    pub cost_usd: Option<f64>,
    /// The same answer with every prompt token at the plain input price, as
    /// it would have cost without prompt caching. The receipt shows the
    /// saving from it. None without a known price.
    pub cost_without_cache_usd: Option<f64>,
}

impl Receipt {
    fn priced(mut self) -> Self {
        self.cost_usd = price_per_mtok(&self.model).map(|(input, output)| {
            (self.input_tokens as f64 * input
                + self.cache_read_tokens as f64 * input * CACHE_READ_FACTOR
                + self.cache_write_tokens as f64 * input * CACHE_WRITE_FACTOR
                + self.output_tokens as f64 * output)
                / 1_000_000.0
        });
        self.cost_without_cache_usd = price_per_mtok(&self.model).map(|(input, output)| {
            ((self.input_tokens + self.cache_read_tokens + self.cache_write_tokens) as f64 * input
                + self.output_tokens as f64 * output)
                / 1_000_000.0
        });
        self
    }
}

/// Usage fields seen in one SSE event. Absent fields stay None so a later
/// event only overwrites what it actually reports (counts are cumulative).
#[derive(Debug, Default, PartialEq)]
struct Meter {
    model: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
}

impl Meter {
    fn from_usage(model: Option<String>, usage: Option<&serde_json::Value>) -> Self {
        let field = |name: &str| usage.and_then(|u| u.get(name)).and_then(|v| v.as_u64());
        Self {
            model,
            input_tokens: field("input_tokens"),
            output_tokens: field("output_tokens"),
            cache_read_tokens: field("cache_read_input_tokens"),
            cache_write_tokens: field("cache_creation_input_tokens"),
        }
    }

    fn is_empty(&self) -> bool {
        *self == Meter::default()
    }
}

/// Collects the meter events of one stream into a receipt.
#[derive(Debug, Default)]
struct ReceiptBuilder {
    receipt: Receipt,
}

impl ReceiptBuilder {
    fn apply(&mut self, meter: Meter) {
        let r = &mut self.receipt;
        if let Some(m) = meter.model {
            r.model = m;
        }
        if let Some(n) = meter.input_tokens {
            r.input_tokens = n;
        }
        if let Some(n) = meter.output_tokens {
            r.output_tokens = n;
        }
        if let Some(n) = meter.cache_read_tokens {
            r.cache_read_tokens = n;
        }
        if let Some(n) = meter.cache_write_tokens {
            r.cache_write_tokens = n;
        }
    }

    /// None when the stream never named a model (no message_start).
    fn finish(self) -> Option<Receipt> {
        (!self.receipt.model.is_empty()).then(|| self.receipt.priced())
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ErrorPayload<'a> {
    request_id: u64,
    code: &'static str,
    message: &'a str,
}

#[derive(Serialize)]
struct MessageRequest {
    model: String,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    messages: Vec<Message>,
    stream: bool,
    // Sonnet 5 and Opus 5 think by default when this field is omitted, which
    // eats into max_tokens and delays first streamed text. It stays disabled:
    // history is stored as plain text and resent on follow-ups, so thinking
    // blocks could not be preserved.
    thinking: ThinkingConfig,
    // Opus only: a request the safety classifiers decline is re-run
    // server-side on Anthropic's recommended fallback model.
    #[serde(skip_serializing_if = "Option::is_none")]
    fallbacks: Option<&'static str>,
}

#[derive(Serialize)]
struct ThinkingConfig {
    #[serde(rename = "type")]
    config_type: &'static str,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Message {
    role: String,
    content: Vec<ContentBlock>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "type")]
pub enum ContentBlock {
    #[serde(rename = "image")]
    Image {
        source: ImageSource,
        /// Set only by `mark_cache_breakpoints`, never taken from the frontend.
        #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
    #[serde(rename = "text")]
    Text {
        text: String,
        #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
}

/// `{"type": "ephemeral"}`: the default 5-minute cache, refreshed for free on
/// every hit. Generally available, no beta header.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
}

const EPHEMERAL: CacheControl = CacheControl { kind: "ephemeral" };

impl ContentBlock {
    /// Images and non-empty text can carry a breakpoint (empty text cannot).
    fn cache_slot(&mut self) -> Option<&mut Option<CacheControl>> {
        match self {
            ContentBlock::Image { cache_control, .. } => Some(cache_control),
            ContentBlock::Text { text, cache_control } if !text.is_empty() => Some(cache_control),
            ContentBlock::Text { .. } => None,
        }
    }
}

/// Puts the breakpoint on the last block of `messages` that can carry one.
fn mark_last_cacheable(messages: &mut [Message]) {
    let slot = messages
        .iter_mut()
        .rev()
        .flat_map(|m| m.content.iter_mut().rev())
        .find_map(ContentBlock::cache_slot);
    if let Some(slot) = slot {
        *slot = Some(EPHEMERAL);
    }
}

/// Prompt caching for follow-ups. A follow-up resends the whole conversation,
/// screenshots included; the earlier turns are a prefix that stays the same
/// from one request to the next (forApi labels images the same way from the
/// first request on), so later requests can read it from the cache.
///
/// Cost, with P = prompt tokens before the new question (mostly screenshots):
/// without caching every follow-up pays P at 1x. Here a single question never
/// writes (it would pay 1.25x for a cache nobody reads; watch compares are
/// single questions too). The first follow-up writes its whole prompt
/// (+0.25 P), every later follow-up within 5 minutes reads it at 0.1x and
/// writes only the new turn (-0.9 P). Two follow-ups: 1.25 + 0.1 = 1.35 P
/// instead of 2 P; three: 1.45 P instead of 3 P. Only a conversation that
/// stops after exactly one follow-up pays the 0.25 P surcharge once.
///
/// Two of the four allowed breakpoints: the last block of the new turn
/// (written for the next follow-up) and the last block before the latest
/// answer, where the previous request wrote. The second keeps the hit even
/// when the new turns hold more than the 20 blocks the API looks back.
/// Prompts below the cacheable minimum (1,024 tokens on Sonnet 5, 512 on
/// Opus 5) are sent uncached by the API without an error or a surcharge.
fn mark_cache_breakpoints(messages: &mut [Message]) {
    let Some(last_answer) = messages.iter().rposition(|m| m.role == "assistant") else {
        return;
    };
    mark_last_cacheable(&mut messages[..last_answer]);
    mark_last_cacheable(messages);
}

#[derive(Serialize, Deserialize, Clone)]
pub struct ImageSource {
    #[serde(rename = "type")]
    source_type: String,
    media_type: String,
    data: String,
}

const SYSTEM_PROMPT: &str = "When you detect QR codes, URLs, links, or web addresses in the screenshot, always present them as complete, fully written-out URLs. Format them as markdown links when possible (e.g. [example.com](https://example.com)). If you decode a QR code, show the full decoded content prominently. When your answer refers to specific places in the image, number them in the text as ①, ②, ③ and end the answer with a fenced code block that opens with ```marks, one line per place: the number, the image it is on (images are numbered across the conversation, starting at 1), its bounding box as [x1, y1, x2, y2] (top-left and bottom-right corners) in pixel coordinates of that image, and a short label, for example `1 image 1 [120, 40, 380, 92] Save button`. Leave the block out when the answer does not point at places in the image. Do not include internal or system XML tags in your response.";

/// Beta header that gates `fallbacks: "default"`.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Shown when Claude or its safety classifiers decline the request.
const REFUSAL_MESSAGE: &str = "Claude declined to answer this request.";

/// Shown when the stream ends (or breaks) before `message_stop`.
const INCOMPLETE_MESSAGE: &str = "The connection dropped before the answer was complete.";

/// Longest API-provided detail quoted in a checkpoint sentence.
const DETAIL_MAX_CHARS: usize = 160;

/// The API's own `error.message` from a JSON error body, if there is one.
fn api_error_message(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .get("error")?
        .get("message")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Shortens an API detail to one readable clause without a trailing period.
fn short_detail(detail: &str) -> String {
    let trimmed = detail.trim().trim_end_matches('.');
    if trimmed.chars().count() <= DETAIL_MAX_CHARS {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(DETAIL_MAX_CHARS).collect();
    format!("{}…", cut.trim_end())
}

/// Maps a non-success HTTP status (and its body) to a checkpoint failure.
fn classify_http(status: u16, body: &str) -> ApiFailure {
    let detail = api_error_message(body);
    match status {
        400 => match detail {
            Some(d) if d.to_lowercase().contains("image") => ApiFailure::new(
                "image_rejected",
                format!("The API could not accept this screenshot: {}.", short_detail(&d)),
            ),
            Some(d) => ApiFailure::new(
                "bad_request",
                format!("The API rejected the request: {}.", short_detail(&d)),
            ),
            None => ApiFailure::new("bad_request", "The API rejected the request (HTTP 400)."),
        },
        401 => ApiFailure::new("invalid_key", "The API key was rejected. Check it in Settings."),
        403 => ApiFailure::new("forbidden", "This API key is not allowed to make this request."),
        404 => ApiFailure::new("not_found", "The selected model is not available for this API key."),
        413 => ApiFailure::new("too_large", "The screenshot is too large to send to the API."),
        429 => ApiFailure::new("rate_limited", "Rate limited by the API. Wait a moment, then retry."),
        500 => ApiFailure::new("server_error", "Anthropic's API had an internal error."),
        529 => ApiFailure::new("overloaded", "Anthropic's API is overloaded right now."),
        s if s >= 500 => ApiFailure::new(
            "server_error",
            format!("Anthropic's API is unavailable right now (HTTP {}).", s),
        ),
        s => ApiFailure::new(
            "http_error",
            format!("The API returned an unexpected error (HTTP {}).", s),
        ),
    }
}

/// Maps an `error` event inside the SSE stream to a checkpoint failure.
fn classify_stream_error(error_type: Option<&str>, message: Option<&str>) -> ApiFailure {
    match error_type {
        Some("overloaded_error") => ApiFailure::new("overloaded", "Anthropic's API is overloaded right now."),
        Some("api_error") => ApiFailure::new("server_error", "Anthropic's API had an internal error."),
        Some("rate_limit_error") => {
            ApiFailure::new("rate_limited", "Rate limited by the API. Wait a moment, then retry.")
        }
        _ => match message.map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => ApiFailure::new(
                "stream_error",
                format!("The API stopped with an error: {}.", short_detail(m)),
            ),
            None => ApiFailure::new("stream_error", "The API stopped with an unknown error."),
        },
    }
}

/// Maps a keychain read failure. A missing entry keeps its own code so the
/// frontend can send the user to Settings.
fn classify_keychain(err: &keyring::Error) -> ApiFailure {
    match err {
        keyring::Error::NoEntry => ApiFailure::new(
            "no_key",
            "No API key configured. Open Settings to add your key.",
        ),
        e => ApiFailure::new(
            "keychain",
            format!(
                "Could not read the API key from the system keychain: {}.",
                short_detail(&e.to_string())
            ),
        ),
    }
}

/// One meaningful event from the SSE stream.
#[derive(Debug, PartialEq)]
enum StreamEvent {
    Text(String),
    /// Model and token counts (message_start, message_delta, fallback switch).
    Meter(Meter),
    Truncated,
    Failed(ApiFailure),
    Stop,
}

/// The JSON of one SSE `data:` line.
fn sse_data(line: &str) -> Option<serde_json::Value> {
    serde_json::from_str(line.strip_prefix("data: ")?).ok()
}

/// Parses one SSE line. Everything that is not a known `data:` event is None.
/// Usage is read separately by `meter_event`.
#[cfg(test)]
fn parse_sse_line(line: &str) -> Option<StreamEvent> {
    main_event(&sse_data(line)?)
}

/// Model and usage carried by an event: `message_start` (model, input and
/// cache tokens), `message_delta` (final output tokens), and a `fallback`
/// content block (the model that takes over after a mid-stream decline).
fn meter_event(event: &serde_json::Value) -> Option<StreamEvent> {
    let meter = match event.get("type").and_then(|t| t.as_str()) {
        Some("message_start") => {
            let message = event.get("message");
            Meter::from_usage(
                message.and_then(|m| m.get("model")).and_then(|m| m.as_str()).map(str::to_owned),
                message.and_then(|m| m.get("usage")),
            )
        }
        Some("message_delta") => Meter::from_usage(None, event.get("usage")),
        Some("content_block_start") => {
            let block = event.get("content_block")?;
            if block.get("type").and_then(|t| t.as_str()) != Some("fallback") {
                return None;
            }
            Meter {
                model: block.pointer("/to/model").and_then(|m| m.as_str()).map(str::to_owned),
                ..Meter::default()
            }
        }
        _ => return None,
    };
    (!meter.is_empty()).then_some(StreamEvent::Meter(meter))
}

fn main_event(event: &serde_json::Value) -> Option<StreamEvent> {
    match event.get("type").and_then(|t| t.as_str()) {
        Some("content_block_delta") => event
            .get("delta")
            .and_then(|d| d.get("text"))
            .and_then(|t| t.as_str())
            .map(|t| StreamEvent::Text(t.to_string())),
        Some("message_delta") => {
            match event
                .get("delta")
                .and_then(|d| d.get("stop_reason"))
                .and_then(|s| s.as_str())
            {
                Some("max_tokens") => Some(StreamEvent::Truncated),
                // Declined by the model or its safety classifiers (with
                // fallbacks: by every model in the chain). Partial text must
                // not be kept as a finished answer.
                Some("refusal") => Some(StreamEvent::Failed(ApiFailure::new("refusal", REFUSAL_MESSAGE))),
                _ => None,
            }
        }
        Some("error") => {
            let error = event.get("error");
            Some(StreamEvent::Failed(classify_stream_error(
                error.and_then(|e| e.get("type")).and_then(|t| t.as_str()),
                error.and_then(|e| e.get("message")).and_then(|m| m.as_str()),
            )))
        }
        Some("message_stop") => Some(StreamEvent::Stop),
        _ => None,
    }
}

/// Takes every complete line out of `buffer` and returns its events.
/// Buffers bytes, not strings: a multi-byte UTF-8 char can be split across
/// network chunks, and per-chunk from_utf8_lossy would corrupt it to U+FFFD.
/// Splitting at b'\n' is safe — UTF-8 continuation bytes are never 0x0A.
fn drain_events(buffer: &mut Vec<u8>) -> Vec<StreamEvent> {
    let mut events = Vec::new();
    while let Some(newline_pos) = buffer.iter().position(|&b| b == b'\n') {
        let line_bytes: Vec<u8> = buffer.drain(..=newline_pos).collect();
        let line_owned = String::from_utf8_lossy(&line_bytes);
        let line = line_owned.trim_end_matches(['\n', '\r']);
        let Some(data) = sse_data(line) else { continue };
        // Usage first: message_delta also carries the stop reason, and a
        // Stop or Failed event ends the read loop.
        events.extend(meter_event(&data));
        events.extend(main_event(&data));
    }
    events
}

/// API model id for the Fast/Deep toggle (`"opus"` is Deep, anything else Fast).
fn model_id(model: &str) -> &'static str {
    if model == "opus" { "claude-opus-5" } else { "claude-sonnet-5" }
}

/// List input prices (USD per million tokens) of the Fast and Deep models, for
/// the image cost in the capture overlay's size label. None = no known price.
#[derive(Serialize, Debug, PartialEq)]
pub struct ImagePrices {
    fast: Option<f64>,
    deep: Option<f64>,
}

#[tauri::command]
pub fn image_prices() -> ImagePrices {
    let input = |choice| price_per_mtok(model_id(choice)).map(|(input, _)| input);
    ImagePrices {
        fast: input("sonnet"),
        deep: input("opus"),
    }
}

fn build_request(model: &str, max_tokens: u32, mut messages: Vec<Message>) -> MessageRequest {
    let opus = model == "opus";
    mark_cache_breakpoints(&mut messages);
    MessageRequest {
        model: model_id(model).to_string(),
        max_tokens,
        system: Some(SYSTEM_PROMPT.to_string()),
        messages,
        stream: true,
        // No output_config.effort: the API default `high` is the highest
        // effort that disabled thinking allows on Opus 5.
        thinking: ThinkingConfig {
            config_type: "disabled",
        },
        fallbacks: opus.then_some("default"),
    }
}

/// Sends a conversation (first question with its screenshot, or any later
/// turn) and streams the answer as `response-chunk` events tagged with
/// `request_id`. Ends with exactly one of: `response-done` (only after
/// `message_stop`), `response-error` (also returned as the command error), or
/// nothing when `cancel_request` aborted it.
#[tauri::command]
pub async fn send_followup(
    app: tauri::AppHandle,
    client: tauri::State<'_, ApiClient>,
    requests: tauri::State<'_, Requests>,
    db: tauri::State<'_, crate::db::DbState>,
    request_id: u64,
    messages_json: String,
    model: String,
    max_tokens: u32,
) -> Result<(), ApiFailure> {
    let Some(registration) = requests.table().start(request_id) else {
        return Ok(());
    };

    let work = async {
        let messages: Vec<Message> = serde_json::from_str(&messages_json).map_err(|e| {
            ApiFailure::new(
                "internal",
                format!("ShotSense could not prepare the request: {}.", short_detail(&e.to_string())),
            )
        })?;
        stream_answer(&app, &client.0, request_id, messages, model, max_tokens).await
    };
    let outcome = Abortable::new(work, registration).await;
    requests.table().finish(request_id);

    match outcome {
        // Cancelled by closing the window: dropping the future closed the
        // connection, so generation (and billing) stops. Nothing to report.
        Err(_aborted) => Ok(()),
        Ok(Ok(receipt)) => {
            if let Some(r) = &receipt {
                // The month total counts every finished answer, also one the
                // window no longer shows. A failed write only loses the total.
                if let Err(e) = crate::db::record_answer(&db, r).await {
                    eprintln!("Could not record answer cost: {e}");
                }
            }
            let _ = app.emit("response-done", DonePayload { request_id, receipt });
            Ok(())
        }
        Ok(Err(failure)) => {
            let _ = app.emit(
                "response-error",
                ErrorPayload {
                    request_id,
                    code: failure.code,
                    message: &failure.message,
                },
            );
            Err(failure)
        }
    }
}

/// Aborts a running request. Unknown ids are remembered briefly so a request
/// cancelled before it registered never starts.
#[tauri::command]
pub fn cancel_request(requests: tauri::State<'_, Requests>, request_id: u64) {
    requests.table().cancel(request_id);
}

/// `SHOTSENSE_SIMULATE=overloaded|stream-break` in debug builds. The answer
/// is faked locally, so no request reaches the API.
#[cfg(debug_assertions)]
async fn simulated_answer(
    app: &tauri::AppHandle,
    request_id: u64,
) -> Option<Result<Option<Receipt>, ApiFailure>> {
    use crate::simulate::{take, Simulation};
    use std::time::Duration;
    if take(Simulation::Overloaded) {
        tokio::time::sleep(Duration::from_millis(400)).await;
        return Some(Err(classify_http(529, "")));
    }
    if take(Simulation::StreamBreak) {
        for text in [
            "This is a simulated answer. ",
            "It streams a few pieces ",
            "and then the connection drops",
        ] {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = app.emit("response-chunk", ChunkPayload { request_id, text });
        }
        return Some(Err(ApiFailure::new("incomplete", INCOMPLETE_MESSAGE)));
    }
    None
}

async fn stream_answer(
    app: &tauri::AppHandle,
    client: &Client,
    request_id: u64,
    messages: Vec<Message>,
    model: String,
    max_tokens: u32,
) -> Result<Option<Receipt>, ApiFailure> {
    #[cfg(debug_assertions)]
    if let Some(outcome) = simulated_answer(app, request_id).await {
        return outcome;
    }

    let api_key = keychain::read_api_key().map_err(|e| classify_keychain(&e))?;

    let request = build_request(&model, max_tokens, messages);

    let mut builder = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", &api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json");
    if request.fallbacks.is_some() {
        builder = builder.header("anthropic-beta", FALLBACK_BETA);
    }

    let response = builder.json(&request).send().await.map_err(|e| {
        let reason = if e.is_timeout() {
            "Timed out reaching the Anthropic API. Check your internet connection."
        } else {
            "Could not reach the Anthropic API. Check your internet connection."
        };
        ApiFailure::new("network", reason)
    })?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(classify_http(status.as_u16(), &body));
    }

    use futures_util::StreamExt;

    let mut stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut receipt = ReceiptBuilder::default();
    let emit_chunk = |text: &str| {
        let _ = app.emit("response-chunk", ChunkPayload { request_id, text });
    };

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| ApiFailure::new("incomplete", INCOMPLETE_MESSAGE))?;
        buffer.extend_from_slice(&chunk);

        for event in drain_events(&mut buffer) {
            match event {
                StreamEvent::Text(text) => emit_chunk(&text),
                StreamEvent::Meter(meter) => receipt.apply(meter),
                StreamEvent::Truncated => {
                    emit_chunk("\n\n---\n*Response truncated (max_tokens reached).*")
                }
                StreamEvent::Failed(failure) => return Err(failure),
                StreamEvent::Stop => return Ok(receipt.finish()),
            }
        }
    }

    // The body ended without message_stop: the answer is partial.
    Err(ApiFailure::new("incomplete", INCOMPLETE_MESSAGE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(model: &str) -> serde_json::Value {
        serde_json::to_value(build_request(model, 4096, Vec::new())).expect("serialize")
    }

    #[test]
    fn deep_uses_opus_5_with_thinking_disabled_and_default_fallbacks() {
        let b = body("opus");
        assert_eq!(b["model"], "claude-opus-5");
        assert_eq!(b["thinking"], serde_json::json!({ "type": "disabled" }));
        assert_eq!(b["fallbacks"], "default");
        assert!(b.get("output_config").is_none());
    }

    #[test]
    fn fast_uses_sonnet_5_without_fallbacks() {
        let b = body("sonnet");
        assert_eq!(b["model"], "claude-sonnet-5");
        assert_eq!(b["thinking"], serde_json::json!({ "type": "disabled" }));
        assert!(b.get("fallbacks").is_none());
        assert!(b.get("output_config").is_none());
    }

    #[test]
    fn system_prompt_forbids_internal_tags_and_never_forbids_thinking() {
        assert!(SYSTEM_PROMPT.ends_with("Do not include internal or system XML tags in your response."));
        let lower = SYSTEM_PROMPT.to_lowercase();
        assert!(!lower.contains("think"));
        assert!(!lower.contains("reason"));
    }

    #[test]
    fn system_prompt_asks_for_pixel_boxes_in_a_marks_block_not_xml() {
        // Parsed by src/lib/marks.ts; marks.test.ts reads the same example line.
        assert!(SYSTEM_PROMPT.contains("fenced code block that opens with ```marks"));
        assert!(SYSTEM_PROMPT.contains("[x1, y1, x2, y2] (top-left and bottom-right corners) in pixel coordinates"));
        assert!(SYSTEM_PROMPT.contains("`1 image 1 [120, 40, 380, 92] Save button`"));
        let marks_at = SYSTEM_PROMPT.find("```marks").unwrap();
        let closing_at = SYSTEM_PROMPT.find("Do not include internal or system XML tags").unwrap();
        assert!(marks_at < closing_at);
        assert!(!SYSTEM_PROMPT.contains('<'));
    }

    // --- checkpoint: error classification -----------------------------------

    #[test]
    fn http_400_about_the_image_names_the_screenshot_without_raw_json() {
        let body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages.0.content.0.image.source.base64: image exceeds 5 MB maximum"}}"#;
        let f = classify_http(400, body);
        assert_eq!(f.code, "image_rejected");
        assert!(f.message.starts_with("The API could not accept this screenshot: "));
        assert!(f.message.ends_with("5 MB maximum."));
        assert!(!f.message.contains('{'));
    }

    #[test]
    fn http_400_other_quotes_only_the_api_message() {
        let body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"max_tokens: too large."}}"#;
        let f = classify_http(400, body);
        assert_eq!(f.code, "bad_request");
        assert_eq!(f.message, "The API rejected the request: max_tokens: too large.");
    }

    #[test]
    fn http_400_without_json_body_still_gives_a_sentence() {
        let f = classify_http(400, "<html>bad</html>");
        assert_eq!(f.code, "bad_request");
        assert_eq!(f.message, "The API rejected the request (HTTP 400).");
    }

    #[test]
    fn server_side_statuses_map_to_plain_sentences() {
        let body = r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert_eq!(classify_http(529, body).code, "overloaded");
        assert_eq!(classify_http(500, "").code, "server_error");
        let f = classify_http(503, "");
        assert_eq!(f.code, "server_error");
        assert!(f.message.contains("HTTP 503"));
        assert_eq!(classify_http(401, "").code, "invalid_key");
        assert_eq!(classify_http(429, "").code, "rate_limited");
        assert_eq!(classify_http(413, "").code, "too_large");
        assert_eq!(classify_http(418, "").code, "http_error");
    }

    #[test]
    fn every_http_failure_is_one_sentence() {
        for status in [400, 401, 403, 404, 413, 418, 429, 500, 502, 529] {
            let f = classify_http(status, "");
            assert!(f.message.ends_with('.'), "{status}: {}", f.message);
            assert!(!f.message.contains("API error ("), "{status}");
        }
    }

    #[test]
    fn long_api_details_are_shortened() {
        let long = "x".repeat(500);
        let body = format!(r#"{{"error":{{"type":"invalid_request_error","message":"{}"}}}}"#, long);
        let f = classify_http(400, &body);
        assert!(f.message.chars().count() < 220);
        assert!(f.message.contains('…'));
    }

    #[test]
    fn keychain_missing_entry_keeps_its_own_code() {
        assert_eq!(classify_keychain(&keyring::Error::NoEntry).code, "no_key");
        let f = classify_keychain(&keyring::Error::PlatformFailure("locked".into()));
        assert_eq!(f.code, "keychain");
        assert!(f.message.starts_with("Could not read the API key from the system keychain"));
    }

    #[test]
    fn stream_error_types_are_classified() {
        assert_eq!(classify_stream_error(Some("overloaded_error"), Some("Overloaded")).code, "overloaded");
        assert_eq!(classify_stream_error(Some("api_error"), None).code, "server_error");
        let f = classify_stream_error(Some("weird_error"), Some("Something odd"));
        assert_eq!(f.code, "stream_error");
        assert_eq!(f.message, "The API stopped with an error: Something odd.");
    }

    // --- checkpoint: SSE parsing ----------------------------------------------

    #[test]
    fn stream_parses_text_stop_refusal_and_truncation() {
        let mut buf = concat!(
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n",
            "\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        )
        .as_bytes()
        .to_vec();
        assert_eq!(
            drain_events(&mut buf),
            vec![StreamEvent::Text("Hi".into()), StreamEvent::Truncated, StreamEvent::Stop]
        );
        assert!(buf.is_empty());

        let refusal = parse_sse_line("data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"}}");
        assert_eq!(refusal, Some(StreamEvent::Failed(ApiFailure::new("refusal", REFUSAL_MESSAGE))));
        assert_eq!(parse_sse_line("data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}"), None);
    }

    #[test]
    fn stream_keeps_incomplete_lines_and_split_utf8_for_the_next_chunk() {
        let line = "data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"Grüße\"}}\n";
        let bytes = line.as_bytes();
        // Split inside the two-byte "ü".
        let split = line.find('ü').unwrap() + 1;
        let mut buf = bytes[..split].to_vec();
        assert!(drain_events(&mut buf).is_empty());
        buf.extend_from_slice(&bytes[split..]);
        assert_eq!(drain_events(&mut buf), vec![StreamEvent::Text("Grüße".into())]);
    }

    #[test]
    fn stream_error_event_becomes_a_failure() {
        let ev = parse_sse_line("data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}");
        match ev {
            Some(StreamEvent::Failed(f)) => assert_eq!(f.code, "overloaded"),
            other => panic!("unexpected {:?}", other),
        }
    }

    // --- cost receipt ------------------------------------------------------------

    /// Feeds a full SSE body through drain_events like stream_answer does and
    /// returns the receipt it would emit with response-done.
    fn receipt_of(body: &str) -> Option<Receipt> {
        let mut buf = body.as_bytes().to_vec();
        let mut builder = ReceiptBuilder::default();
        for event in drain_events(&mut buf) {
            match event {
                StreamEvent::Meter(m) => builder.apply(m),
                StreamEvent::Stop => return builder.finish(),
                _ => {}
            }
        }
        panic!("no message_stop in test body");
    }

    #[test]
    fn receipt_reads_model_and_usage_from_message_start_and_delta() {
        let r = receipt_of(concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-5\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":3100,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":0,\"output_tokens\":1}}}\n",
            "\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":420}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ))
        .expect("receipt");
        assert_eq!(r.model, "claude-opus-5");
        assert_eq!((r.input_tokens, r.output_tokens), (3100, 420));
        // 3100 * $5/M + 420 * $25/M = 0.0155 + 0.0105
        assert!((r.cost_usd.unwrap() - 0.026).abs() < 1e-12, "{:?}", r.cost_usd);
    }

    #[test]
    fn receipt_prices_cache_reads_and_writes() {
        let r = receipt_of(concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-sonnet-5\",\"usage\":{\"input_tokens\":100,\"cache_creation_input_tokens\":2000,\"cache_read_input_tokens\":10000,\"output_tokens\":1}}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":50}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ))
        .unwrap();
        assert_eq!((r.cache_write_tokens, r.cache_read_tokens), (2000, 10000));
        // $2/M input: 100*2 + 2000*2*1.25 + 10000*2*0.1 = 200 + 5000 + 2000; 50*$10/M = 500
        assert!((r.cost_usd.unwrap() - 7700.0 / 1e6).abs() < 1e-12);
        // Without the cache all 12,100 prompt tokens at $2/M: 24,200 + 500
        assert!((r.cost_without_cache_usd.unwrap() - 24_700.0 / 1e6).abs() < 1e-12);
    }

    #[test]
    fn receipt_without_cache_costs_the_same_both_ways() {
        let r = Receipt { model: "claude-opus-5".into(), input_tokens: 3100, output_tokens: 420, ..Receipt::default() }
            .priced();
        assert_eq!(r.cost_usd, r.cost_without_cache_usd);
        let unknown = Receipt { model: "claude-future-9".into(), input_tokens: 1, ..Receipt::default() }.priced();
        assert_eq!(unknown.cost_without_cache_usd, None);
    }

    // --- prompt caching -------------------------------------------------------

    fn text(t: &str) -> serde_json::Value {
        serde_json::json!({ "type": "text", "text": t })
    }

    fn image(data: &str) -> serde_json::Value {
        serde_json::json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } })
    }

    fn turn(role: &str, content: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({ "role": role, "content": content })
    }

    /// The request body for a conversation given as frontend JSON.
    fn sent(model: &str, conversation: &[serde_json::Value]) -> serde_json::Value {
        let messages: Vec<Message> = serde_json::from_value(serde_json::Value::from(conversation.to_vec())).unwrap();
        serde_json::to_value(build_request(model, 4096, messages)).unwrap()
    }

    /// (message index, block index) of every block that carries cache_control.
    fn breakpoints(body: &serde_json::Value) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (i, m) in body["messages"].as_array().unwrap().iter().enumerate() {
            for (j, b) in m["content"].as_array().unwrap().iter().enumerate() {
                if let Some(c) = b.get("cache_control") {
                    assert_eq!(c, &serde_json::json!({ "type": "ephemeral" }));
                    out.push((i, j));
                }
            }
        }
        out
    }

    fn first_question() -> Vec<serde_json::Value> {
        vec![turn("user", vec![text("Image 1:"), image("SHOT"), text("What is this?")])]
    }

    #[test]
    fn a_single_question_writes_no_cache() {
        for model in ["sonnet", "opus"] {
            let body = sent(model, &first_question());
            assert!(breakpoints(&body).is_empty());
            assert!(!body.to_string().contains("cache_control"));
        }
        // A watch compare is a single question with two images.
        let pair = [turn("user", vec![text("Image 1:"), image("A"), text("Image 2:"), image("B"), text("Compare")])];
        assert!(breakpoints(&sent("sonnet", &pair)).is_empty());
    }

    #[test]
    fn the_first_follow_up_caches_up_to_its_question() {
        let mut c = first_question();
        c.push(turn("assistant", vec![text("An error dialog.")]));
        c.push(turn("user", vec![text("How do I fix it?")]));
        // Before the answer (where a second follow-up finds it again) and at the end.
        assert_eq!(breakpoints(&sent("opus", &c)), vec![(0, 2), (2, 0)]);
    }

    #[test]
    fn later_follow_ups_read_where_the_previous_request_wrote() {
        let mut c = first_question();
        c.push(turn("assistant", vec![text("An error dialog.")]));
        c.push(turn("user", vec![text("How do I fix it?")]));
        let second = breakpoints(&sent("sonnet", &c));
        c.push(turn("assistant", vec![text("Restart it.")]));
        c.push(turn("user", vec![text("Image 2:"), image("NEW"), text("And now?")]));
        let third = breakpoints(&sent("sonnet", &c));
        // The third request reads at the second's last breakpoint and writes at its own end.
        assert_eq!(third, vec![(2, 0), (4, 2)]);
        assert_eq!(third[0], *second.last().unwrap());
        assert!(third.len() <= 4);
    }

    #[test]
    fn breakpoints_skip_empty_text_and_can_sit_on_an_image() {
        let c = [
            turn("user", vec![image("SHOT"), text("")]),
            turn("assistant", vec![text("Seen.")]),
            turn("user", vec![text("Image 2:"), image("MORE"), text("")]),
        ];
        assert_eq!(breakpoints(&sent("sonnet", &c)), vec![(0, 0), (2, 1)]);
    }

    #[test]
    fn cache_control_from_the_frontend_is_ignored() {
        let mut block = text("What is this?");
        block["cache_control"] = serde_json::json!({ "type": "ephemeral", "ttl": "1h" });
        let body = sent("sonnet", &[turn("user", vec![block])]);
        assert!(breakpoints(&body).is_empty());
    }

    #[test]
    fn earlier_turns_are_sent_unchanged_from_one_request_to_the_next() {
        // The cache matches on content; cache_control itself moves along.
        let strip = |body: &serde_json::Value| {
            let mut b = body["messages"].clone();
            for m in b.as_array_mut().unwrap() {
                for block in m["content"].as_array_mut().unwrap() {
                    block.as_object_mut().unwrap().remove("cache_control");
                }
            }
            b
        };
        let mut c = first_question();
        c.push(turn("assistant", vec![text("An error dialog.")]));
        c.push(turn("user", vec![text("How do I fix it?")]));
        let second = sent("opus", &c);
        c.push(turn("assistant", vec![text("Restart it.")]));
        c.push(turn("user", vec![text("Thanks")]));
        let third = sent("opus", &c);
        assert_eq!(strip(&second).as_array().unwrap()[..], strip(&third).as_array().unwrap()[..3]);
        // Everything that sits before the messages in the cached prefix is fixed too.
        assert_eq!(second["system"], third["system"]);
        assert_eq!(second["thinking"], third["thinking"]);
    }

    #[test]
    fn receipt_names_the_fallback_model_not_the_requested_one() {
        // Pre-output fallback: message_start already names the fallback model.
        let pre = receipt_of(concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-opus-4-8\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"fallback\",\"from\":{\"model\":\"claude-opus-5\"},\"to\":{\"model\":\"claude-opus-4-8\"}}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ))
        .unwrap();
        assert_eq!(pre.model, "claude-opus-4-8");

        // Mid-stream fallback: the switch arrives as a fallback content block.
        let mid = receipt_of(concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-opus-5\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Part\"}}\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"fallback\",\"from\":{\"model\":\"claude-opus-5\"},\"to\":{\"model\":\"claude-opus-4-8\"}}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":30}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ))
        .unwrap();
        assert_eq!(mid.model, "claude-opus-4-8");
        assert_eq!(mid.output_tokens, 30);
    }

    #[test]
    fn unknown_model_gets_tokens_but_no_price() {
        let r = receipt_of(concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-future-9\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":7}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        ))
        .unwrap();
        assert_eq!((r.input_tokens, r.output_tokens), (10, 7));
        assert_eq!(r.cost_usd, None);
    }

    #[test]
    fn stream_without_message_start_has_no_receipt() {
        assert_eq!(receipt_of("data: {\"type\":\"message_stop\"}\n"), None);
    }

    #[test]
    fn usage_on_a_truncated_answer_arrives_before_the_stop() {
        let mut buf = concat!(
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":4096}}\n",
            "data: {\"type\":\"message_stop\"}\n",
        )
        .as_bytes()
        .to_vec();
        let events = drain_events(&mut buf);
        assert!(matches!(&events[0], StreamEvent::Meter(m) if m.output_tokens == Some(4096)));
        assert_eq!(events[1..], [StreamEvent::Truncated, StreamEvent::Stop]);
    }

    #[test]
    fn price_table_matches_exact_ids_and_dated_snapshots_only() {
        assert_eq!(price_per_mtok("claude-opus-5"), Some((5.0, 25.0)));
        assert_eq!(price_per_mtok("claude-opus-5-5"), Some((4.0, 20.0)));
        assert_eq!(price_per_mtok("claude-sonnet-4-6"), Some((3.0, 15.0)));
        assert_eq!(price_per_mtok("claude-haiku-4-5-20251001"), Some((1.0, 5.0)));
        // No prefix guessing.
        assert_eq!(price_per_mtok("claude-opus-5-1"), None);
        assert_eq!(price_per_mtok("claude-opus"), None);
        assert_eq!(price_per_mtok(""), None);
    }

    #[test]
    fn image_prices_are_the_input_prices_of_fast_and_deep() {
        assert_eq!(
            image_prices(),
            ImagePrices {
                fast: Some(2.0),
                deep: Some(5.0),
            }
        );
        let json = serde_json::to_value(image_prices()).unwrap();
        assert_eq!(json, serde_json::json!({ "fast": 2.0, "deep": 5.0 }));
    }

    #[test]
    fn receipts_saved_in_the_conversation_are_not_sent_to_the_api() {
        // The frontend stores a receipt on each assistant turn; serde ignores
        // it when parsing, and the re-serialized request has no such field.
        let json = r#"[{"role":"user","content":[{"type":"text","text":"q"}]},{"role":"assistant","content":[{"type":"text","text":"a"}],"receipt":{"model":"claude-opus-5","inputTokens":1,"outputTokens":2,"cacheReadTokens":0,"cacheWriteTokens":0,"costUsd":0.1}}]"#;
        let messages: Vec<Message> = serde_json::from_str(json).expect("parses with receipt");
        let body = serde_json::to_string(&build_request("opus", 4096, messages)).unwrap();
        assert!(!body.contains("receipt"));
        assert!(!body.contains("costUsd"));
    }

    #[test]
    fn done_payload_serializes_the_receipt_in_camel_case() {
        let payload = DonePayload {
            request_id: 3,
            receipt: Some(Receipt { model: "claude-opus-5".into(), input_tokens: 1, ..Receipt::default() }.priced()),
        };
        let v = serde_json::to_value(payload).unwrap();
        assert_eq!(v["requestId"], 3);
        assert_eq!(v["receipt"]["model"], "claude-opus-5");
        assert_eq!(v["receipt"]["inputTokens"], 1);
        assert!(v["receipt"]["costUsd"].is_number());
        assert!(v["receipt"].get("cacheReadTokens").is_some());
    }

    // --- checkpoint: cancellation -----------------------------------------------

    #[test]
    fn cancel_aborts_a_running_request() {
        use futures_util::FutureExt;
        let mut table = RequestTable::default();
        let reg = table.start(7).expect("registers");
        let fut = Abortable::new(futures_util::future::pending::<()>(), reg);
        assert!(table.cancel(7));
        assert!(matches!(fut.now_or_never(), Some(Err(_))));
        assert!(table.running.is_empty());
    }

    #[test]
    fn cancel_before_start_prevents_the_request() {
        let mut table = RequestTable::default();
        assert!(!table.cancel(9));
        assert!(table.start(9).is_none());
        // The tombstone is consumed once; a later request with a new id runs.
        assert!(table.start(10).is_some());
    }

    #[test]
    fn finish_forgets_the_request() {
        let mut table = RequestTable::default();
        let _reg = table.start(1).expect("registers");
        table.finish(1);
        assert!(table.running.is_empty());
    }
}
