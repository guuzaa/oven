use std::{error::Error, io, time::Instant};

use eventsource_stream::EventStreamError;
use reqwest::{Response, Version};
use tracing::field::debug as debug_value;

use crate::{ModelId, ProviderError, ProviderKind, ProviderName};

/// Track complete SSE events only. Comments, framing and partial events are excluded.
pub(super) struct Diagnostics {
    started: Instant,
    provider: ProviderName,
    model: ModelId,
    protocol: ProviderKind,
    status: Option<u16>,
    http: Option<Version>,
    headers_ms: Option<u64>,
    first_event_ms: Option<u64>,
    last_event: Option<Instant>,
    events: u64,
    data_bytes: u64,
}

impl Diagnostics {
    pub fn new(provider: &ProviderName, model: &ModelId, protocol: ProviderKind) -> Self {
        Self {
            started: Instant::now(),
            provider: provider.clone(),
            model: model.clone(),
            protocol,
            status: None,
            http: None,
            headers_ms: None,
            first_event_ms: None,
            last_event: None,
            events: 0,
            data_bytes: 0,
        }
    }

    pub fn opened(&mut self, response: &Response) {
        self.headers_ms = Some(self.started.elapsed().as_millis() as u64);
        self.status = Some(response.status().as_u16());
        self.http = Some(response.version());
    }

    pub fn open_failed(&mut self, error: &ProviderError) {
        self.status = match error {
            ProviderError::Transport(err) => return self.failed("open", Some(err)),
            ProviderError::Api { status, .. } => Some(*status),
            ProviderError::RateLimit { .. } => Some(429),
            ProviderError::Auth(_) => return self.failed("auth", None),
            _ => return self.failed("request", None),
        };
        self.failed("open", None);
    }

    pub fn received(&mut self, len: usize) {
        let now = Instant::now();
        if self.events == 0 {
            self.first_event_ms = Some(now.duration_since(self.started).as_millis() as u64);
        }
        self.last_event = Some(now);
        self.events += 1;
        self.data_bytes += len as u64;
    }

    pub fn read_failed(&self, error: &EventStreamError<reqwest::Error>) {
        match error {
            EventStreamError::Transport(err) => self.failed("body", Some(err)),
            EventStreamError::Utf8(_) => self.failed("utf8", None),
            EventStreamError::Parser(_) => self.failed("sse", None),
        }
    }

    // Never format upstream errors, headers, or event data. They can contain
    // credentials, request URLs, partial responses or tool arguments.
    pub fn failed(&self, stage: &'static str, error: Option<&reqwest::Error>) {
        let mut cause = error.map(|e| e as &(dyn Error + 'static));
        let mut io_kind = None;
        let mut h2_reason = None;
        let mut h2_frame = None;
        while let Some(err) = cause {
            if let Some(io) = err.downcast_ref::<io::Error>() {
                io_kind = Some(io.kind());
            }
            if let Some(h2) = err.downcast_ref::<h2::Error>() {
                h2_reason = h2.reason();
                if h2.is_reset() {
                    h2_frame = Some("RST_STREAM");
                } else if h2.is_go_away() {
                    h2_frame = Some("GOAWAY");
                }
            }
            cause = err.source();
        }
        tracing::warn!(
            target: "oven_llm::stream",
            provider = self.provider.slug(), model = self.model.as_str(),
            protocol = %self.protocol, stage, status = self.status,
            http = self.http.map(debug_value),
            headers_ms = self.headers_ms, first_event_ms = self.first_event_ms,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            events = self.events, sse_data_bytes = self.data_bytes,
            since_last_event_ms = self.last_event.map(|at| at.elapsed().as_millis() as u64),
            timeout = error.is_some_and(reqwest::Error::is_timeout),
            connect = error.is_some_and(reqwest::Error::is_connect),
            decode = error.is_some_and(reqwest::Error::is_decode),
            io_kind = io_kind.map(debug_value), h2_frame, h2_reason = h2_reason.map(debug_value),
            "provider stream failed"
        );
    }
}
