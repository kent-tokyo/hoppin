//! Content-bound approval of quality exceptions. The caller persists requests
//! and authorizes reviewers; the engine always revalidates the complete input.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewProof {
    pub step: String,
    pub digest: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRule {
    pub name: String,
    pub metric: String,
    pub value: String,
    pub min: Option<String>,
    pub max: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    pub proof: ReviewProof,
    pub rows: u64,
    pub rules: Vec<ReviewRule>,
}

#[derive(Debug)]
pub struct QualityReview {
    nonce: String,
    approved: BTreeMap<String, String>,
    definition: Mutex<Option<String>>,
    pending: Mutex<Vec<ReviewRequest>>,
}
impl QualityReview {
    /// A new review session. A nonce separates otherwise identical runs.
    pub fn fresh() -> Self {
        Self::new(
            format!("{:016x}{:016x}", fastrand::u64(..), fastrand::u64(..)),
            Vec::new(),
        )
        .expect("generated nonce")
    }
    /// Restore a previously authorized session. Only the application, after
    /// authenticating its reviewer, may supply proofs here.
    pub fn new(nonce: String, approved: Vec<ReviewProof>) -> Result<Self, String> {
        if nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid quality review nonce".into());
        }
        let mut map = BTreeMap::new();
        for proof in approved {
            if proof.step.is_empty()
                || proof.digest.len() != 64
                || !proof.digest.bytes().all(|b| b.is_ascii_hexdigit())
                || map.insert(proof.step, proof.digest).is_some()
            {
                return Err("invalid or repeated quality review proof".into());
            }
        }
        Ok(Self {
            nonce,
            approved: map,
            definition: Mutex::new(None),
            pending: Mutex::new(Vec::new()),
        })
    }
    pub fn nonce(&self) -> &str {
        &self.nonce
    }
    pub fn approvals(&self) -> Vec<ReviewProof> {
        self.approved
            .iter()
            .map(|(step, digest)| ReviewProof {
                step: step.clone(),
                digest: digest.clone(),
            })
            .collect()
    }
    pub fn pending(&self) -> Vec<ReviewRequest> {
        self.pending
            .lock()
            .expect("quality review mutex poisoned")
            .clone()
    }
    pub(crate) fn bind(&self, definition: &str) -> Result<(), String> {
        let digest = Sha256::digest(definition.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let mut bound = self
            .definition
            .lock()
            .map_err(|_| "quality review mutex poisoned")?;
        if bound.is_some() {
            return Err("a quality review session can be used for one run only".into());
        }
        *bound = Some(digest);
        Ok(())
    }
    pub(crate) fn request(
        &self,
        step: &str,
        rows: u64,
        schema: &hoppin_core::data::Schema,
        config: &super::GateOptions,
        input_digest: &[u8],
        rules: Vec<ReviewRule>,
    ) -> Result<bool, String> {
        let definition = self
            .definition
            .lock()
            .map_err(|_| "quality review mutex poisoned")?
            .clone()
            .ok_or("quality review is not bound to a definition")?;
        let content = serde_json::to_vec(&(
            "hoppin-quality-review-v1",
            &self.nonce,
            definition,
            step,
            rows,
            schema,
            config,
            input_digest,
        ))
        .map_err(|e| e.to_string())?;
        let digest = Sha256::digest(content)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if self.approved.get(step) == Some(&digest) {
            return Ok(true);
        }
        let request = ReviewRequest {
            proof: ReviewProof {
                step: step.into(),
                digest,
            },
            rows,
            rules,
        };
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| "quality review mutex poisoned")?;
        if pending.iter().any(|p| p.proof.step == step) {
            return Err("quality gate requested review more than once".into());
        }
        pending.push(request);
        Ok(false)
    }
}
