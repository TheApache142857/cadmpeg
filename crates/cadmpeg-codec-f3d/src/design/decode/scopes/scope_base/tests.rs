// SPDX-License-Identifier: Apache-2.0

use super::{is_scope_class, rigid_transform_tail_references, ScopeBaseForm, StreamScopeForm};
use crate::design::decode::meta::decode_feature_timelines;
use crate::design::test_support::design_type;
use crate::records::entity_header::{DesignTimelineItemHistory, SegmentTypeData};
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::zip_fixture::with_scan;
use crate::test_support::{lp_utf16, push_reference_u64, typed_local_reference};

const SCOPE: &str = super::SCOPE_BASE_TYPE_GUID;
const EVALUATION: &str = super::EVALUATION_BASE_TYPE_GUID;
const ITEM: &str = super::ITEM_BASE_TYPE_GUID;
const KEY: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const TARGET_TYPE: &str = "074F9459-89C2-4B7D-8AB4-DCE67AE944FE";
/// The specified versions of the scope, evaluation and item base types.
const VERSIONS: [[u32; 3]; 5] = [[1, 2, 1], [1, 3, 1], [3, 3, 1], [4, 3, 1], [4, 3, 2]];

fn rows([scope, evaluation, item]: [u32; 3]) -> Vec<SegmentTypeData> {
    vec![
        design_type(SCOPE, Some(EVALUATION), scope, "Fusion", vec![]),
        design_type(EVALUATION, Some(ITEM), evaluation, "Fusion", vec![]),
        design_type(ITEM, None, item, "Fusion", vec![]),
    ]
}

/// Members of one scope block that the versions do not select.
#[derive(Clone, Default)]
struct Block<'a> {
    kind: &'a str,
    label: &'a str,
    members: &'a [u32],
    associated: &'a [u32],
    typed: bool,
    slot: Option<u32>,
    closing: Option<u32>,
    state: [u8; 3],
    flags: [u8; 2],
}

fn reference(bytes: &mut Vec<u8>, target: Option<u32>, typed: bool) {
    let Some(target) = target else {
        bytes.push(0);
        return;
    };
    if typed {
        typed_local_reference(bytes, u64::from(target), TARGET_TYPE);
    } else {
        push_reference_u64(bytes, u64::from(target));
    }
}

fn evaluation(bytes: &mut Vec<u8>, [_, evaluation, item]: [u32; 3], typed: bool, flags: [u8; 2]) {
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    if evaluation == 3 {
        bytes.extend_from_slice(&7_u32.to_le_bytes());
    }
    reference(bytes, Some(41), typed);
    if item == 2 {
        bytes.push(1);
    }
    bytes.extend_from_slice(&flags);
    reference(bytes, Some(42), typed);
}

impl Block<'_> {
    /// The block after `prefix` zero bytes.
    fn bytes(&self, versions: [u32; 3], prefix: usize) -> Vec<u8> {
        let mut bytes = vec![0; prefix];
        lp_utf16(&mut bytes, KEY);
        bytes.resize(bytes.len() + if versions[0] == 1 { 1 } else { 3 }, 0);
        bytes.extend_from_slice(&u32::try_from(self.members.len()).unwrap().to_le_bytes());
        for member in self.members {
            reference(&mut bytes, Some(*member), self.typed);
        }
        bytes.extend_from_slice(&5_u32.to_le_bytes());
        lp_utf16(&mut bytes, self.kind);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bytes, self.label);
        bytes.extend_from_slice(&u32::try_from(self.associated.len()).unwrap().to_le_bytes());
        for member in self.associated {
            reference(&mut bytes, Some(*member), self.typed);
        }
        bytes.extend_from_slice(&self.state);
        reference(&mut bytes, Some(40), self.typed);
        if versions[0] == 4 {
            reference(&mut bytes, self.slot, self.typed);
        }
        bytes.extend_from_slice(&4_u32.to_le_bytes());
        evaluation(&mut bytes, versions, self.typed, self.flags);
        reference(&mut bytes, self.closing, self.typed);
        bytes.push(0);
        bytes
    }
}

fn cases<'a>() -> Vec<Block<'a>> {
    let plain = Block {
        kind: "Extrude",
        members: &[11, 12],
        ..Block::default()
    };
    vec![
        plain.clone(),
        Block {
            label: "Rib",
            associated: &[9, 13],
            closing: Some(9),
            ..plain.clone()
        },
        Block {
            typed: true,
            state: [0, 1, 0],
            flags: [1, 0],
            ..plain.clone()
        },
        Block {
            kind: "",
            members: &[],
            ..plain
        },
    ]
}

#[test]
fn each_version_set_selects_its_own_members() {
    for versions in VERSIONS {
        let stated = StreamScopeForm::of(rows(versions).iter());
        for case in cases() {
            for slot in [None, Some(14)] {
                if slot.is_some() && versions[0] != 4 {
                    continue;
                }
                let case = Block {
                    slot,
                    ..case.clone()
                };
                let bytes = case.bytes(versions, 30);
                let block = stated.read(&bytes, 11, bytes.len()).unwrap();
                let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                assert_eq!(block.kind, case.kind);
                assert_eq!(block.label.as_deref().unwrap_or(""), case.label);
                assert_eq!(word(block.reference_count_at) as usize, case.members.len());
                assert_eq!(word(block.history_at), 5);
                assert_eq!(word(block.previous_history_at), 4);
                assert_eq!(bytes[block.state_at..][..3], case.state);
                assert_eq!(bytes[block.flags_at..][..2], case.flags);
                assert_eq!(block.typed(), case.typed);
                let targets = |run: &[Option<super::BlockReference>]| {
                    run.iter()
                        .map(|reference| reference.as_ref().unwrap().target)
                        .collect::<Vec<_>>()
                };
                assert_eq!(targets(&block.references), case.members);
                assert_eq!(targets(&block.associated), case.associated);
                assert_eq!(block.results.target, 40);
                assert_eq!(block.slot.map(|slot| slot.target), case.slot);
                assert_eq!(block.companion.target, 41);
                assert_eq!(block.timestamps.target, 42);
                assert_eq!(block.closing.map(|closing| closing.target), case.closing);
                for other in VERSIONS.into_iter().filter(|other| *other != versions) {
                    assert!(
                        StreamScopeForm::of(rows(other).iter())
                            .read(&bytes, 11, bytes.len())
                            .is_none(),
                        "{versions:?} read as {other:?}"
                    );
                }
                assert!(StreamScopeForm::Unstated
                    .read(&bytes, 11, bytes.len())
                    .is_some());
            }
        }
    }
}

#[test]
fn a_block_with_an_inadmissible_member_is_unread() {
    let versions = [4, 3, 2];
    let form = StreamScopeForm::of(rows(versions).iter());
    let case = Block {
        kind: "Extrude",
        members: &[11],
        ..Block::default()
    };
    let bytes = case.bytes(versions, 30);
    let block = form.read(&bytes, 11, bytes.len()).unwrap();
    let key_at = 30 + 4;
    for (name, at, value) in [
        ("key", key_at, b'z'),
        ("key zero", block.reference_count_at - 1, 1),
        ("ordinal", block.kind_end, 0),
        ("zero word", block.kind_end + 4, 1),
        ("null results", block.results.at, 0),
        ("marker", block.flags_at - 1, 0),
        ("no-result flag", block.flags_at, 2),
        ("rolled-back flag", block.flags_at + 1, 2),
        ("state without no-result", block.state_at, 1),
        ("negative duration", block.previous_history_at + 15, 0xbf),
        ("final zero", bytes.len() - 1, 1),
    ] {
        let mut changed = bytes.clone();
        changed[at] = value;
        assert!(form.read(&changed, 11, changed.len()).is_none(), "{name}");
    }
    assert!(form.read(&bytes, 31, bytes.len()).is_none());
    let mut longer = bytes;
    longer.push(0);
    assert!(form.read(&longer, 11, longer.len()).is_none());
}

#[test]
fn a_timeline_item_states_the_history_of_its_block() {
    const REMOVAL: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
    const ITEM_RECORD: u32 = 700;
    let histories = |versions: [u32; 3], class_base: &'static str, body: &[u8]| {
        let mut archive = RecordArchive::new();
        archive.append((REMOVAL, 3), ITEM_RECORD, body, &[]);
        archive.derive(REMOVAL, class_base);
        for ((guid, base), version) in [
            (SCOPE, Some(EVALUATION)),
            (EVALUATION, Some(ITEM)),
            (ITEM, None),
        ]
        .into_iter()
        .zip(versions)
        {
            archive.class(guid, version, &[]);
            if let Some(base) = base {
                archive.derive(guid, base);
            }
        }
        let bytes = archive.finish(&[], ITEM_RECORD);
        with_scan(&bytes, |scan| {
            decode_feature_timelines(scan, &mut Vec::new()).unwrap()
        })
        .iter()
        .flat_map(|timeline| timeline.item_histories().to_vec())
        .collect::<Vec<_>>()
    };
    let history = |state, previous_state, associated_records: &[u64]| DesignTimelineItemHistory {
        record_index: u64::from(ITEM_RECORD),
        state,
        associated_records: associated_records.to_vec(),
        previous_state,
    };
    let block = Block {
        kind: "RemoveInstance",
        associated: &[9, ITEM_RECORD, 13, 9],
        closing: Some(ITEM_RECORD),
        ..Block::default()
    };
    for versions in VERSIONS {
        let form = StreamScopeForm::of(rows(versions).iter());
        let stored = |block: &Block<'_>, state: u32| {
            let mut bytes = block.bytes(versions, 30);
            let at = form.read(&bytes, 0, bytes.len()).unwrap().history_at;
            bytes[at..at + 4].copy_from_slice(&state.to_le_bytes());
            bytes
        };
        let stateless = stored(&block, u32::MAX);
        assert_eq!(
            histories(versions, SCOPE, &stateless),
            [history(None, Some(4), &[9, 13])]
        );
        assert_eq!(
            histories(versions, SCOPE, &stored(&block, 5)),
            [history(Some(5), Some(4), &[9, 13])]
        );
        let flagged = Block {
            flags: [1, 0],
            ..block.clone()
        };
        assert!(histories(versions, SCOPE, &stored(&flagged, 5)).is_empty());
        assert_eq!(
            histories(versions, SCOPE, &stored(&flagged, u32::MAX)).len(),
            1
        );
        assert!(histories(versions, KEY, &stateless).is_empty());
        let mut longer = stateless.clone();
        longer.push(0);
        assert!(histories(versions, SCOPE, &longer).is_empty());
    }
    assert!(histories([5, 3, 2], SCOPE, &block.bytes([4, 3, 2], 30)).is_empty());
}

#[test]
fn the_type_table_states_the_form_with_one_row_for_each_base() {
    for (form, versions) in ScopeBaseForm::ALL.into_iter().zip(VERSIONS) {
        assert_eq!(
            StreamScopeForm::of(rows(versions).iter()),
            StreamScopeForm::Stated(form)
        );
    }
    let unseen = StreamScopeForm::of(rows([5, 3, 2]).iter());
    assert_eq!(unseen, StreamScopeForm::Unspecified([5, 3, 2]));
    assert!(unseen.version_loss("Design").is_some());
    let mut repeated = rows([4, 3, 2]);
    repeated.push(repeated[0].clone());
    let mut foreign = rows([4, 3, 2]);
    foreign[1].module = "Body".into();
    for table in [&repeated[..], &foreign[..], &rows([4, 3, 2])[..2]] {
        let form = StreamScopeForm::of(table.iter());
        assert_eq!(form, StreamScopeForm::Unstated);
        assert!(form.version_loss("Design").is_none());
        assert!(form.unread_loss(&[0; 40], "Design", 0, 40).is_none());
    }
    let stated = StreamScopeForm::of(rows([4, 3, 2]).iter());
    assert!(stated.version_loss("Design").is_none());
    assert!(stated.unread_loss(&[0; 40], "Design", 0, 40).is_some());
}

#[test]
fn scope_classes_reach_the_scope_base_through_the_table() {
    const MIDDLE: &str = "2FCB0587-233E-449B-9724-9AAE5AA23647";
    const CLASS: &str = "D7015B81-AB4D-4C89-BED7-AA4411E1964A";
    let mut table = rows([4, 3, 2]);
    table.push(design_type(CLASS, Some(MIDDLE), 4, "Fusion", vec![]));
    assert!(!is_scope_class(&table[3], table.iter()));
    table.push(design_type(MIDDLE, Some(SCOPE), 1, "Fusion", vec![]));
    assert!(is_scope_class(&table[3], table.iter()));
    assert!(is_scope_class(&table[4], table.iter()));
    assert!(!is_scope_class(&table[0], table.iter()));
    let cycle = [
        design_type(CLASS, Some(MIDDLE), 1, "Fusion", vec![]),
        design_type(MIDDLE, Some(CLASS), 1, "Fusion", vec![]),
    ];
    assert!(!is_scope_class(&cycle[0], cycle.iter()));
}

#[test]
fn a_rigid_transform_tail_counts_its_present_references() {
    for (version, slots) in [(2, 7), (3, 9)] {
        for versions in [[3, 3, 1], [4, 3, 1], [4, 3, 2]] {
            for (typed, held) in [(false, 0), (false, 3), (true, 0), (true, 2)] {
                let mut bytes = vec![0; 7];
                bytes.extend_from_slice(&1_u32.to_le_bytes());
                reference(&mut bytes, Some(9), typed);
                for slot in 0..slots {
                    reference(&mut bytes, (slot >= slots - held).then_some(20), typed);
                }
                evaluation(&mut bytes, versions, typed, [0, 0]);
                bytes.push(0);
                reference(&mut bytes, Some(9), typed);
                let form = StreamScopeForm::of(rows(versions).iter());
                let read = |bytes: &[u8], version, form| {
                    rigid_transform_tail_references(bytes, 5, version, form)
                };
                assert_eq!(read(&bytes, version, form), Some(held));
                assert_eq!(read(&bytes, version, StreamScopeForm::Unstated), Some(held));
                assert_eq!(read(&bytes, 5 - version, form), None);
                assert_eq!(read(&bytes, 4, form), None);
                let other = if versions[2] == 2 {
                    [4, 3, 1]
                } else {
                    [4, 3, 2]
                };
                assert_eq!(
                    read(&bytes, version, StreamScopeForm::of(rows(other).iter())),
                    None
                );
                let mut foreign = bytes.clone();
                let closing = foreign.len() - if typed { 50 } else { 10 };
                foreign[closing] = 8;
                assert_eq!(read(&foreign, version, form), None);
                let mut longer = bytes;
                longer.push(0);
                assert_eq!(read(&longer, version, form), None);
            }
        }
    }
}
