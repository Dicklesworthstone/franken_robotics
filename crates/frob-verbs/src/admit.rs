//! Pure byte admission for raw argument documents (N34-20). No file
//! access, resolution, key binding or work allocation happens here.
use crate::{
    envelope::{RefusalFields, Tree, escape_ptr},
    operator::argument_fields,
};
use frob_core::refusal::Repair;

pub use frob_core::json::DEFAULT_MAX_BYTES as MAX_ARGUMENT_BYTES;

/// Decode one JSON object before merging separately parsed argument flags.
pub fn argument_document(bytes: &[u8]) -> Result<Vec<(String, Tree)>, Box<RefusalFields>> {
    match Tree::parse(bytes) {
        Ok(Tree::Obj(entries)) => Ok(entries),
        Ok(_) => Err(Box::new(argument_fields("args", "Expected a JSON object."))),
        Err(fault) => {
            let mut fields = argument_fields("args", "The argument document is invalid.");
            fields.pointer = fault.pointer;
            if let Some(dup) = fault.duplicate {
                // Admission identifies the enclosing object. The request
                // refusal points at the offending decoded member itself.
                fields.pointer.push('/');
                fields.pointer.push_str(&escape_ptr(&dup.name));
                fields.detail = Some("duplicate-member-name".to_owned());
                fields.observed = format!("duplicate-member:{}", dup.name);
                fields.repairs = vec![
                    Repair::new("Remove the repeated member."),
                    Repair::new("If two values were meant, send two requests."),
                ];
            } else {
                fields.observed = format!("{} at byte {}", fault.kind, fault.offset);
                fields.repairs = vec![Repair::new(
                    "Re-encode as UTF-8 JSON within the stated limits.",
                )];
            }
            Err(Box::new(fields))
        }
    }
}
