// SPDX-License-Identifier: Apache-2.0
//! Design streams holding several complete envelopes of one external
//! `Component Insert` scope.
//!
//! Each envelope is the 395-byte class-`258` form of `docs/formats/f3d.md`:
//! an occurrence identity, a marked relation reference at offset 33 and a
//! rigid transform at offset 46, followed by the generic one-reference table,
//! the current history-state identity, the feature-family name and an 87-byte
//! fixed tail whose preceding history-state identity is at tail offset 31.
//! Its 57-byte relation names an occurrence placement with the same transform.

use super::component_insert_frames::{insert_carrier, TargetForm};
use super::streams_fixture::design_metastream_with_records;
use crate::test_support::lp_utf16;

#[derive(Clone, Copy)]
pub(crate) struct ComponentInsertEnvelope {
    pub(crate) translation_cm: [f64; 3],
    pub(crate) history_state_id: u32,
    pub(crate) previous_history_state_id: u32,
}

const SCOPE: u32 = 2_000;
const FIRST_CARRIER: u32 = 2_100;
const OCCURRENCE_IDENTITY: u64 = 0x0001_0203_0405_0607;
const ROLE: &str = "0f0e0d0c-0b0a-0908-0706-050403020100";
const SCOPE_FRAME: usize = 395;
const SCOPE_TAIL: usize = 87;
const PREVIOUS_HISTORY_STATE_AT: usize = 31;
const RELATION_FRAME: usize = 57;

fn header(out: &mut Vec<u8>, class_tag: &[u8; 3], record_index: u32) {
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(class_tag);
    out.extend_from_slice(&record_index.to_le_bytes());
}

fn marked(out: &mut Vec<u8>, record_index: u32, zero_tail: usize) {
    out.push(1);
    out.extend_from_slice(&record_index.to_le_bytes());
    out.resize(out.len() + zero_tail, 0);
}

fn push_rigid_transform(out: &mut Vec<u8>, [x, y, z]: [f64; 3]) {
    let rows = [
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, y],
        [0.0, 0.0, 1.0, z],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for value in rows.into_iter().flatten() {
        out.extend_from_slice(&f64::to_le_bytes(value));
    }
}

pub(crate) fn component_insert_design(envelopes: &[ComponentInsertEnvelope]) -> (Vec<u8>, Vec<u8>) {
    let mut bulk = Vec::new();
    for (envelope, carrier) in envelopes.iter().zip((FIRST_CARRIER..).step_by(10)) {
        let relation = carrier + 1;

        let [x, y, z] = envelope.translation_cm;
        bulk.extend(insert_carrier(
            carrier,
            6,
            TargetForm::Occurrence,
            ROLE,
            Some([
                [1.0, 0.0, 0.0, x],
                [0.0, 1.0, 0.0, y],
                [0.0, 0.0, 1.0, z],
                [0.0, 0.0, 0.0, 1.0],
            ]),
        ));

        let relation_at = bulk.len();
        header(&mut bulk, b"302", relation);
        bulk.extend_from_slice(&[0; 10]);
        marked(&mut bulk, carrier, 8);
        marked(&mut bulk, carrier, 7);
        marked(&mut bulk, SCOPE, 6);
        assert_eq!(bulk.len() - relation_at, RELATION_FRAME);
        header(&mut bulk, b"259", relation);

        let scope_at = bulk.len();
        header(&mut bulk, b"300", SCOPE);
        bulk.extend_from_slice(&[0; 10]);
        bulk.extend_from_slice(&OCCURRENCE_IDENTITY.to_le_bytes());
        bulk.extend_from_slice(&[0; 4]);
        marked(&mut bulk, relation, 6);
        bulk.extend_from_slice(&[1, 0]);
        push_rigid_transform(&mut bulk, envelope.translation_cm);
        lp_utf16(&mut bulk, "00000000-0000-0000-0000-000000000000");
        bulk.extend_from_slice(&[0; 3]);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        marked(&mut bulk, relation, 6);
        bulk.extend_from_slice(&envelope.history_state_id.to_le_bytes());
        lp_utf16(&mut bulk, "Component Insert");
        let tail_at = bulk.len();
        assert_eq!(tail_at - scope_at, SCOPE_FRAME - SCOPE_TAIL);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        bulk.resize(tail_at + PREVIOUS_HISTORY_STATE_AT, 0);
        bulk.extend_from_slice(&envelope.previous_history_state_id.to_le_bytes());
        bulk.resize(scope_at + SCOPE_FRAME, 0);
        header(&mut bulk, b"258", SCOPE);
    }
    let meta = design_metastream_with_records(&[], &[]);
    (bulk, meta)
}

const INSERT_RELATION_TYPE: &str = "5E1A7C3D-0B2F-4A61-9D8E-7C6B5A4F3E2D";
const COMPONENT_INSERT_TYPE: &str = "428B5C6E-8F2C-42D7-83B7-2C09BD91F83E";

/// A 57-byte relation followed by a 399-byte `Component Insert` scope whose
/// relation names `carrier`. The scope stores the dynamic / 259 prologue, the
/// occurrence identity, its marked relation reference at offset 37, the
/// insertion matrix at offset 50 and the null component GUID at offset 178.
/// The scope is `relation + 2`; its 87-byte fixed tail stores the feature
/// ordinal and the preceding history-state identity at tail offset 31.
/// The relation and scope have class tags 257 and 258, the type-table
/// positions after one carrier type. Returns the bytes and the
/// `(type GUID, record index, offset)` of the relation and the scope.
pub(crate) fn unbound_matrix_insert(
    carrier: u32,
    relation: u32,
    translation_cm: [f64; 3],
) -> (Vec<u8>, [(&'static str, u64, u64); 2]) {
    const FRAME: usize = 399;
    const TAIL: usize = 87;
    let scope = relation + 2;
    let mut bytes = Vec::new();
    header(&mut bytes, b"257", relation);
    bytes.extend_from_slice(&[0; 10]);
    marked(&mut bytes, carrier, 8);
    marked(&mut bytes, relation + 1, 7);
    marked(&mut bytes, scope, 6);
    assert_eq!(bytes.len(), RELATION_FRAME);
    header(&mut bytes, b"260", relation);

    let scope_at = bytes.len();
    header(&mut bytes, b"258", scope);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
    bytes.extend_from_slice(&OCCURRENCE_IDENTITY.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    marked(&mut bytes, relation, 6);
    bytes.extend_from_slice(&[1, 0]);
    push_rigid_transform(&mut bytes, translation_cm);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    marked(&mut bytes, relation, 6);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "Component Insert");
    let tail_at = bytes.len();
    assert_eq!(tail_at - scope_at, FRAME - TAIL);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.resize(tail_at + PREVIOUS_HISTORY_STATE_AT, 0);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.resize(scope_at + FRAME, 0);
    header(&mut bytes, b"259", scope);
    let records = [
        (INSERT_RELATION_TYPE, u64::from(relation), 0),
        (
            COMPONENT_INSERT_TYPE,
            u64::from(scope),
            u64::try_from(scope_at).unwrap(),
        ),
    ];
    (bytes, records)
}
