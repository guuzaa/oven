//! Shared by turn capture and the desktop undo preview.
use oven_llm::ToolUse;
use sha2::{Digest, Sha256};
use std::sync::Arc;

const MAX_EDITS: usize = 128;
const MAX_BYTES: usize = 256 * 1024;
pub type Edits = Arc<[(String, String)]>;

pub fn edit_batch(call: &ToolUse) -> Option<Edits> {
    let edits = call.input()["edit"].as_array()?;
    if call.name() != "file_edit" || edits.is_empty() || edits.len() > MAX_EDITS {
        return None;
    }
    let mut budget = MAX_BYTES;
    edits
        .iter()
        .map(|e| {
            let before = e["old_string"].as_str()?;
            let after = e["new_string"].as_str()?;
            budget = budget.checked_sub(before.len() + after.len())?;
            (!after.is_empty()).then(|| (before.to_owned(), after.to_owned()))
        })
        .collect()
}

fn editable(text: &str) -> bool {
    text.len() <= MAX_BYTES && !text.as_bytes().contains(&0)
}

// Prepare an unsaved draft only. Never reverse a partial or ambiguous batch.
pub fn reverse_edits(original: &str, batches: &[Edits]) -> Option<(String, usize)> {
    if !editable(original) || batches.iter().map(|batch| batch.len()).sum::<usize>() > MAX_EDITS {
        return None;
    }
    let mut result = original.to_owned();
    let mut first = 0;
    for (before, after) in batches.iter().rev().flat_map(|batch| batch.iter().rev()) {
        if after.is_empty() {
            return None;
        }
        first = result.find(after)?;
        if result.rfind(after)? != first {
            return None;
        }
        result.replace_range(first..first + after.len(), before);
        if !editable(&result) {
            return None;
        }
    }
    let line = result[..first].bytes().filter(|&b| b == b'\n').count() + 1;
    (result != original).then_some((result, line))
}

/// Include the draft so a partial history cannot undo only some of the edits.
pub fn undo_fingerprint(current: &str, draft: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update((current.len() as u64).to_le_bytes())
        .chain_update(current.as_bytes())
        .chain_update(draft.as_bytes())
        .finalize()
        .into()
}
