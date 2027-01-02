use crate::DomainError;
use contract::{ErrorCode, RequestId};
use std::collections::HashSet;

pub const MAX_RETAINED_REQUESTS: usize = 4096;
pub const REQUEST_RETENTION_MS: u64 = 86_400_000;
/// How many answered requests are kept for replay. A redelivery follows its call within moments, and
/// every commit rewrites all that is kept, so a busy day must neither fill the store nor slow it down.
pub const MAX_SETTLED_REQUESTS: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetainedRequest {
    pub request_id: RequestId,
    pub payload_sha256: String,
    pub expires_at_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DedupDecision {
    Admit,
    Replay,
    BypassForTaskCancel,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DedupIndex {
    entries: Vec<RetainedRequest>,
}

impl DedupIndex {
    /// The index a store kept, checked as a whole.
    pub fn restore(entries: Vec<RetainedRequest>) -> Result<Self, DomainError> {
        let mut identities = HashSet::with_capacity(entries.len());
        for entry in &entries {
            require_digest(&entry.payload_sha256)?;
            if !identities.insert(entry.request_id.as_str()) {
                return Err(DomainError::invalid("request_id is retained twice"));
            }
        }
        if entries.len() > MAX_RETAINED_REQUESTS {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                "retained request capacity is full",
            ));
        }
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[RetainedRequest] {
        &self.entries
    }

    pub fn decide_and_reserve(
        &mut self,
        request_id: RequestId,
        payload_sha256: String,
        now_ms: u64,
        task_cancel: bool,
    ) -> Result<DedupDecision, DomainError> {
        if task_cancel {
            return Ok(DedupDecision::BypassForTaskCancel);
        }
        require_digest(&payload_sha256)?;
        self.entries
            .retain(|entry| entry.expires_at_ms.is_none_or(|expiry| expiry > now_ms));
        if let Some(existing) = self
            .entries
            .iter()
            .find(|entry| entry.request_id == request_id)
        {
            return if existing.payload_sha256 == payload_sha256 {
                Ok(DedupDecision::Replay)
            } else {
                Err(DomainError::invalid(
                    "request_id was retained with different request content",
                ))
            };
        }
        if self.entries.len() == MAX_RETAINED_REQUESTS {
            return Err(DomainError::new(
                ErrorCode::ResourceLimit,
                "retained request capacity is full",
            ));
        }
        self.entries.push(RetainedRequest {
            request_id,
            payload_sha256,
            expires_at_ms: None,
        });
        Ok(DedupDecision::Admit)
    }

    /// Forgets the requests whose window has passed and, beyond [`MAX_SETTLED_REQUESTS`], those
    /// answered longest ago. One still running is never forgotten.
    pub fn forget_old(&mut self, now_ms: u64) {
        self.entries
            .retain(|entry| entry.expires_at_ms.is_none_or(|expiry| expiry > now_ms));
        let mut settled = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| entry.expires_at_ms.map(|expiry| (expiry, index)))
            .collect::<Vec<_>>();
        settled.sort_unstable();
        settled.truncate(settled.len().saturating_sub(MAX_SETTLED_REQUESTS));
        let old = settled
            .into_iter()
            .map(|(_, index)| index)
            .collect::<HashSet<_>>();
        let mut index = 0;
        self.entries.retain(|_| {
            let keep = !old.contains(&index);
            index += 1;
            keep
        });
    }

    /// Forgets one answered request.
    pub fn forget(&mut self, request_id: &RequestId) {
        self.entries
            .retain(|entry| entry.expires_at_ms.is_none() || &entry.request_id != request_id);
    }

    pub fn settle(
        &mut self,
        request_id: &RequestId,
        terminal_at_ms: u64,
    ) -> Result<u64, DomainError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| &entry.request_id == request_id)
            .ok_or_else(|| DomainError::new(ErrorCode::NotFound, "request_id is not retained"))?;
        if let Some(expiry) = entry.expires_at_ms {
            return Ok(expiry);
        }
        let expiry = terminal_at_ms
            .checked_add(REQUEST_RETENTION_MS)
            .ok_or_else(|| {
                DomainError::new(ErrorCode::ResourceLimit, "retained request time exhausted")
            })?;
        entry.expires_at_ms = Some(expiry);
        Ok(expiry)
    }
}

fn require_digest(payload_sha256: &str) -> Result<(), DomainError> {
    if payload_sha256.len() == 64
        && payload_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Ok(())
    } else {
        Err(DomainError::invalid(
            "payload_sha256 must be lowercase hexadecimal SHA-256",
        ))
    }
}
