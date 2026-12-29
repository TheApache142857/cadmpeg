// SPDX-License-Identifier: Apache-2.0
use crate::design::decode::sketch::older_container::{
    older_containers, read_listed, OlderContainer, OLDER_CONTAINER_VERSIONS, SKETCH_FRAME_TYPE_GUID,
};
use crate::design::decode::sketch::CURRENT_SKETCH_CONTAINER_VERSION;
use crate::design::decode::sketch::SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_MEMBER_TYPE_GUID;
use crate::design::decode::sketch::SKETCH_CONTAINER_TYPE_GUID;
use crate::design::decode::sketch::{
    decode_sketch_member_display_name, decode_sketch_visibility_member,
};
use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH;

pub(super) const ENTITY_SUFFIX: u64 = 201;
const STREAM: &str = "Design/BulkStream.dat";

fn decode_with_losses(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> (
    Vec<(
        u64,
        cadmpeg_f3d_native::records::sketch_placement::DesignSketchVisibility,
    )>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let (visibilities, losses, _) = decode_with_given_up(bytes, metadata);
    (visibilities, losses)
}

#[track_caller]
fn assert_single_loss(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    code: crate::loss::F3dLossCode,
    subject: &str,
) {
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, code.kind());
    assert!(losses[0].message.contains(subject), "{}", losses[0].message);
}

/// The losses other than the one assumed loss that each stream with an older
/// container or a version 3 member charges.
#[track_caller]
fn past_the_assumed_version(
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let assumed = crate::loss::F3dLossCode::SketchContainerVersionAssumed.kind();
    let (assumed, others): (Vec<_>, _) = losses.into_iter().partition(|loss| loss.code == assumed);
    assert_eq!(assumed.len(), 1, "{assumed:?}");
    others
}

fn decode_with_given_up(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> (
    Vec<(
        u64,
        cadmpeg_f3d_native::records::sketch_placement::DesignSketchVisibility,
    )>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
    Vec<crate::design::decode::record::GivenUpFrame>,
) {
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let visibilities = super::super::decode_sketch_visibilities_in_stream(
        bytes,
        metadata,
        STREAM,
        &mut losses,
        &mut given_up,
    )
    .unwrap()
    .into_iter()
    .map(|(entity, visibility, _)| (entity, visibility))
    .collect();
    (visibilities, losses, given_up)
}

fn listed(bytes: &[u8]) -> Option<OlderContainer> {
    read_listed(bytes, 0, ENTITY_SUFFIX)
}

/// A member of type version 3 that lists the records 210 and 211.
fn listed_member(owner_type: Option<&str>, flag: u8, visible: u8, name: &str) -> Vec<u8> {
    let mut bytes = member(1, 1)[..28].to_vec();
    if let Some(owner_type) = owner_type {
        crate::test_support::lp_ascii(&mut bytes, owner_type);
    }
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(&[flag, visible]);
    crate::test_support::lp_utf16(&mut bytes, name);
    push_records(&mut bytes, owner_type.is_some());
    bytes
}

fn push_records(bytes: &mut Vec<u8>, typed: bool) {
    bytes.push(0);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for record in [210u64, 211] {
        bytes.push(1);
        bytes.extend_from_slice(&record.to_le_bytes());
        if typed {
            crate::test_support::lp_ascii(bytes, "C2CEDAE7-1716-47C1-B7B1-07B70081D0FB");
        }
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.push(0);
}

fn record_indices(container: &OlderContainer) -> Vec<u32> {
    let records = container.records.iter();
    records.map(|record| record.value).collect()
}

pub(super) fn member(stream_ordinal: u32, visible: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"256");
    bytes.extend_from_slice(&ENTITY_SUFFIX.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.push(1);
    bytes.extend_from_slice(&203u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&stream_ordinal.to_le_bytes());
    bytes.push(0);
    bytes.push(visible);
    bytes.push(1);
    bytes.extend_from_slice(&300u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes
}

fn visibility_stream() -> (Vec<u8>, crate::metastream::MetaStream) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"256");
    bytes.extend_from_slice(&ENTITY_SUFFIX.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(0);
    bytes.extend_from_slice(&5u32.to_le_bytes());
    for unit in "0_201".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut visibility = member(1, 1);
    visibility[4..7].copy_from_slice(b"257");
    bytes.extend_from_slice(&visibility);

    let segment_type = |type_guid: &str,
                        base_type_guid: Option<&str>,
                        version: u32,
                        module: &str,
                        entity_ids: Vec<u64>| {
        cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
            byte_offset: 0,
            type_guid: type_guid.to_owned().try_into().expect("type GUID"),
            type_guid_offset: 0,
            base_type_guid: base_type_guid.map_or(
                cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent,
                |value| cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
                    value: value.to_owned().try_into().expect("base GUID"),
                    offset: 0,
                },
            ),
            version,
            version_offset: 0,
            module: module.into(),
            entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                entity_ids
                    .into_iter()
                    .map(|value| cadmpeg_f3d_native::records::identity::Located {
                        value,
                        offset: 0,
                    })
                    .collect(),
            ),
        }
    };
    let metadata = crate::metastream::MetaStream {
        types: vec![
            segment_type(
                SKETCH_CONTAINER_TYPE_GUID,
                Some(SKETCH_CONTAINER_MEMBER_TYPE_GUID),
                18,
                DESIGN_MODULE_SKETCH,
                vec![ENTITY_SUFFIX],
            ),
            segment_type(
                SKETCH_CONTAINER_MEMBER_TYPE_GUID,
                Some(SKETCH_CONTAINER_MEMBER_BASE_TYPE_GUID),
                4,
                "Geometry",
                Vec::new(),
            ),
        ],
        records: vec![crate::metastream::RecordIndexEntry {
            entity_id: ENTITY_SUFFIX,
            bulk_offset: 0,
        }],
        secondary_records: Vec::new(),
    };

    (bytes, metadata)
}

#[test]
fn unreadable_visibility_keeps_its_sibling_visibility() {
    use crate::design::test_support::primary_record;
    use crate::test_support::{lp_ascii, lp_utf16};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    let (mut bytes, mut metadata) = visibility_stream();
    *bytes.last_mut().unwrap() = 1;
    let sibling_start = bytes.len();
    lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&202u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(0);
    lp_utf16(&mut bytes, "0_202");
    let mut sibling = member(2, 1);
    sibling[4..7].copy_from_slice(b"257");
    sibling[7..15].copy_from_slice(&202u64.to_le_bytes());
    bytes.extend_from_slice(&sibling);
    metadata.records.push(primary_record(202, sibling_start));
    metadata.types[0].entities = ReferenceRun::unlocated(vec![ENTITY_SUFFIX, 202]);
    let (rows, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, 202);
    assert!(rows[0].1.visible);
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == crate::loss::F3dLossCode::SketchContainerUndecoded.kind())
            .count(),
        1
    );
}

fn collection_stream(
    named_collection: u64,
    collections: &[(u64, &[u64])],
) -> (Vec<u8>, crate::metastream::MetaStream) {
    collection_stream_version(named_collection, collections, 4)
}

fn collection_stream_version(
    named_collection: u64,
    collections: &[(u64, &[u64])],
    version: u32,
) -> (Vec<u8>, crate::metastream::MetaStream) {
    collection_stream_form(named_collection, collections, version, None)
}

fn collection_stream_form(
    named_collection: u64,
    collections: &[(u64, &[u64])],
    version: u32,
    member_type: Option<&str>,
) -> (Vec<u8>, crate::metastream::MetaStream) {
    let (mut bytes, mut metadata) = visibility_stream();
    let member_at = bytes.len() - member(1, 1).len();
    bytes[member_at + 37..member_at + 45].copy_from_slice(&named_collection.to_le_bytes());
    let mut collection_type = metadata.types[1].clone();
    collection_type.type_guid = "5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF"
        .to_owned()
        .try_into()
        .unwrap();
    collection_type.version = version;
    collection_type.entities = cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
        collections.iter().map(|(id, _)| *id).collect(),
    );
    metadata.types.push(collection_type);
    for (id, members) in collections {
        let collection_at = bytes.len();
        crate::test_support::lp_ascii(&mut bytes, "258");
        bytes.extend_from_slice(&u32::try_from(*id).unwrap().to_le_bytes());
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        crate::test_support::lp_ascii(&mut bytes, "crv_tag_id_idx");
        crate::test_support::lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&7u64.to_le_bytes());
        if version == 3 {
            bytes.extend_from_slice(&[0; 6]);
        }
        bytes.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
        for target in *members {
            bytes.push(1);
            bytes.extend_from_slice(&target.to_le_bytes());
            if let Some(member_type) = member_type {
                crate::test_support::lp_ascii(&mut bytes, member_type);
            }
            bytes.extend_from_slice(&[0; 2]);
        }
        metadata.records.push(crate::metastream::RecordIndexEntry {
            entity_id: *id,
            bulk_offset: cadmpeg_core::decode::u64_from_index(collection_at),
        });
    }
    (bytes, metadata)
}

#[test]
fn repeated_or_conflicting_members_keep_the_direct_binding() {
    for collections in [
        vec![(300, vec![ENTITY_SUFFIX, ENTITY_SUFFIX])],
        vec![(300, vec![ENTITY_SUFFIX]), (400, vec![ENTITY_SUFFIX])],
    ] {
        let borrowed: Vec<_> = collections
            .iter()
            .map(|(id, members)| (*id, members.as_slice()))
            .collect();
        let (bytes, metadata) = collection_stream(300, &borrowed);
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(visibilities[0].1.ordinal_collection.unwrap().get(), 300);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SketchMembershipConflict.kind()
        );
    }
}

#[test]
fn unresolved_direct_container_drops_the_binding_and_reports_loss() {
    let (bytes, metadata) = collection_stream(400, &[(300, &[])]);
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(visibilities[0].1.ordinal_collection, None);
    assert_single_loss(
        &losses,
        crate::loss::F3dLossCode::SketchOwnerUnresolved,
        "container 400",
    );
}

#[test]
fn unknown_collection_run_target_reports_a_loss() {
    let (bytes, metadata) = collection_stream(300, &[(300, &[ENTITY_SUFFIX, 202])]);
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(visibilities[0].1.ordinal_collection.unwrap().get(), 300);
    assert_single_loss(
        &losses,
        crate::loss::F3dLossCode::SketchOwnerUnresolved,
        "Sketch 202 listed by container 300",
    );
}

fn append_folder(
    bytes: &mut Vec<u8>,
    metadata: &mut crate::metastream::MetaStream,
    name: &str,
    flag: u8,
    zero_count: usize,
) {
    let offset = bytes.len();
    crate::test_support::lp_ascii(bytes, "259");
    bytes.extend_from_slice(&500u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 5]);
    bytes.push(flag);
    bytes.extend_from_slice(&[0; 5]);
    let units: Vec<_> = name.encode_utf16().collect();
    bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    for target in [ENTITY_SUFFIX, 300] {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    }
    bytes.extend(vec![0; zero_count]);
    bytes.push(1);
    bytes.extend_from_slice(&21u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    let mut folder_type = metadata.types[1].clone();
    folder_type.type_guid = "45B3FDEA-5EBA-4B33-ADF8-47041CAC3602"
        .to_owned()
        .try_into()
        .unwrap();
    folder_type.base_type_guid = cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
        value: "A193F53F-86D7-4F45-A01C-51F5ECEEFC0E"
            .to_owned()
            .try_into()
            .unwrap(),
        offset: 0,
    };
    folder_type.version = 1;
    folder_type.entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![500]);
    metadata.types.push(folder_type);
    metadata.records.push(crate::metastream::RecordIndexEntry {
        entity_id: 500,
        bulk_offset: cadmpeg_core::decode::u64_from_index(offset),
    });
}

#[test]
fn folder_sketch_uses_parent_collection() {
    for (name, flag, zero_count) in [("Folder Name", 0, 8), ("", 1, 4)] {
        let (mut bytes, mut metadata) = collection_stream(500, &[(300, &[500])]);
        append_folder(&mut bytes, &mut metadata, name, flag, zero_count);
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(visibilities[0].1.ordinal_collection.unwrap().get(), 300);
        assert_eq!(losses.len(), 2);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::SketchFolderUnprojected.kind()
        );
        assert_eq!(
            losses[1].code,
            crate::loss::F3dLossCode::SketchFolderClosingReference.kind()
        );
        assert!(losses[1].message.contains("record 21"));
    }
}

#[test]
fn unread_folder_charges_one_loss_for_its_sketches() {
    let (mut bytes, mut metadata) = collection_stream(500, &[(300, &[500])]);
    append_folder(&mut bytes, &mut metadata, "Folder Name", 2, 8);
    let (visibilities, losses, given_up) = decode_with_given_up(&bytes, &metadata);
    assert_eq!(visibilities.len(), 1);
    assert_eq!(visibilities[0].1.ordinal_collection, None);
    assert!(losses.is_empty(), "{losses:?}");
    // §3.3: the folder frame is given up as a part, and the give-up names
    // the folder.
    let [frame] = given_up.as_slice() else {
        panic!("one given-up folder frame: {given_up:?}");
    };
    assert_eq!(frame.span().0, STREAM);
    let (cause, text) = frame.reason();
    assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Undecoded);
    assert!(text.contains("sketch folder 500"), "{text}");
}

#[test]
fn sketch_visibility_requires_plain_nonzero_local_collection_reference() {
    let valid = member(1, 1);
    for end in 36..47 {
        assert!(decode_sketch_visibility_member(&valid[..end], 0, ENTITY_SUFFIX).is_none());
    }
    let mut null_target = valid.clone();
    null_target[37..45].fill(0);
    assert!(decode_sketch_visibility_member(&null_target, 0, ENTITY_SUFFIX).is_none());
    let mut cross_segment = valid.clone();
    cross_segment[46] = 1;
    cross_segment.extend_from_slice(&1u32.to_le_bytes());
    assert!(decode_sketch_visibility_member(&cross_segment, 0, ENTITY_SUFFIX).is_none());
    let mut typed = valid[..45].to_vec();
    crate::test_support::lp_ascii(&mut typed, SKETCH_CONTAINER_TYPE_GUID);
    typed.extend_from_slice(&[0; 2]);
    assert!(decode_sketch_visibility_member(&typed, 0, ENTITY_SUFFIX).is_none());
    let (mut bytes, metadata) = visibility_stream();
    bytes.truncate(bytes.len() - 10);
    let (rows, losses) = decode_with_losses(&bytes, &metadata);
    assert!(rows.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::SketchContainerUndecoded.kind()));
}

#[test]
fn sketch_member_display_name_rejects_blank_and_control_characters() {
    for invalid in ["   ", "\t", "Outline\0Tail", "Line\nBreak"] {
        let mut bytes = member(1, 1);
        crate::test_support::lp_utf16(&mut bytes, invalid);
        assert_eq!(decode_sketch_member_display_name(&bytes, 0), None);
        let bytes = listed_member(None, 0, 1, invalid);
        assert_eq!(listed(&bytes).unwrap().display_name, None);
    }
}

#[test]
fn good_container_survives_a_neighbour_with_an_unrecognised_header() {
    let (good, mut metadata) = visibility_stream();
    let mut bad = good.clone();
    bad[7..15].copy_from_slice(&(ENTITY_SUFFIX + 1).to_le_bytes());
    bad[15] = 1;
    let good_at = bad.len();
    let mut bytes = bad;
    bytes.extend_from_slice(&good);
    metadata.types[0].entities = cadmpeg_f3d_native::records::identity::ReferenceRun::located(
        [ENTITY_SUFFIX + 1, ENTITY_SUFFIX]
            .into_iter()
            .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
            .collect(),
    );
    metadata.records = vec![
        crate::metastream::RecordIndexEntry {
            entity_id: ENTITY_SUFFIX + 1,
            bulk_offset: 0,
        },
        crate::metastream::RecordIndexEntry {
            entity_id: ENTITY_SUFFIX,
            bulk_offset: cadmpeg_core::decode::u64_from_index(good_at),
        },
    ];
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(visibilities.len(), 1);
    assert_eq!(visibilities[0].0, ENTITY_SUFFIX);
    assert!(visibilities[0].1.visible);
    let unrecognised = losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::F3dLossCode::SketchContainerHeaderUnrecognized.kind()
        })
        .collect::<Vec<_>>();
    assert_eq!(unrecognised.len(), 1);
    assert!(unrecognised[0].message.contains("202"));
}

#[test]
fn a_container_that_the_decoder_does_not_read_is_reported() {
    let (bytes, metadata) = visibility_stream();
    let mut version = metadata.clone();
    version.types[0].version = CURRENT_SKETCH_CONTAINER_VERSION + 1;
    let mut older = metadata.clone();
    older.types[0].version = OLDER_CONTAINER_VERSIONS.start() - 1;
    let mut member_version = metadata.clone();
    member_version.types[1].version = 5;
    let mut repeated = metadata.clone();
    repeated.types.push(metadata.types[0].clone());
    let mut missing = metadata;
    missing.types[0].entities =
        cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![ENTITY_SUFFIX, 777]);
    for (metadata, subject, read) in [
        (version, "201", 0),
        (older, "201", 0),
        (member_version, "201", 0),
        (repeated, "201", 0),
        (missing, "777", 1),
    ] {
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(visibilities.len(), read);
        assert_eq!(
            losses
                .iter()
                .filter(|loss| {
                    loss.code == crate::loss::F3dLossCode::SketchContainerUndecoded.kind()
                        && loss.message.contains(subject)
                })
                .count(),
            1,
            "{losses:?}"
        );
    }
}

#[test]
fn a_collection_that_two_type_rows_register_costs_only_the_binding() {
    let (bytes, mut metadata) = collection_stream(300, &[(300, &[ENTITY_SUFFIX])]);
    metadata.types.push(metadata.types[2].clone());
    let (visibilities, losses, given_up) = decode_with_given_up(&bytes, &metadata);
    assert_eq!(visibilities.len(), 1);
    assert_eq!(visibilities[0].1.ordinal_collection, None);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].message.contains("300"), "{losses:?}");
    assert!(given_up.is_empty());
}

#[test]
fn a_listed_member_states_its_flags_and_name_after_either_owner_form() {
    for (owner_type, ordinal_offset) in [(None, 30), (Some(SKETCH_FRAME_TYPE_GUID), 70)] {
        for (flag, visible) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            for name in ["", "Outline"] {
                let bytes = listed_member(owner_type, flag, visible, name);
                let member = listed(&bytes).unwrap();
                assert!(member.listed);
                assert_eq!(member.visibility.stream_ordinal.get(), 5);
                assert_eq!(member.visibility.stream_ordinal_offset(), ordinal_offset);
                assert_eq!(member.visibility.sketch_flag, flag == 1);
                assert_eq!(member.visibility.visible, visible == 1);
                assert_eq!(member.visibility.ordinal_collection, None);
                assert_eq!(
                    member.display_name.as_deref(),
                    Some(name).filter(|name| !name.is_empty())
                );
                assert_eq!(record_indices(&member), [210, 211]);
            }
        }
    }
}

#[test]
fn a_listed_member_that_does_not_frame_is_refused() {
    let valid = listed_member(None, 0, 1, "Outline");
    assert!(listed(&valid).is_some());
    let name_end = 40 + 2 * "Outline".len();
    for (at, value) in [
        (7, 9),
        (15, 1),
        (20, 0),
        (30, 0),
        (34, 2),
        (35, 2),
        (name_end, 1),
    ] {
        let mut bytes = valid.clone();
        bytes[at] = value;
        assert!(listed(&bytes).is_none(), "byte {at}");
    }
    let mut long_name = valid.clone();
    long_name[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(listed(&long_name).is_none());
    assert!(listed(&listed_member(None, 0, 1, &"n".repeat(256))).is_some());
    assert!(listed(&listed_member(None, 0, 1, &"n".repeat(257))).is_none());
    assert!(listed(&valid[..name_end]).is_none());
    let foreign = listed_member(Some(SKETCH_CONTAINER_TYPE_GUID), 0, 1, "");
    assert!(listed(&foreign).is_none());
}

/// The primary record of a container of type version 16 with no relation and
/// no dimension frame.
fn unnamed_container() -> Vec<u8> {
    let mut bytes = Vec::new();
    crate::test_support::lp_ascii(&mut bytes, "256");
    bytes.extend_from_slice(&u32::try_from(ENTITY_SUFFIX).unwrap().to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(0);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&6u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&210u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 3]);
    crate::test_support::lp_utf16(&mut bytes, "11111111-2222-4333-8444-555555555555");
    bytes.extend_from_slice(&[0, 1, 1]);
    bytes
}

fn unnamed_stream(
    member: &[u8],
    member_version: u32,
    collections: &[(u64, &[u64])],
) -> (Vec<u8>, crate::metastream::MetaStream) {
    let (named, mut metadata) = collection_stream_version(300, collections, 3);
    let mut bytes = unnamed_container();
    metadata.secondary_records = vec![crate::metastream::RecordIndexEntry {
        entity_id: ENTITY_SUFFIX,
        bulk_offset: cadmpeg_core::decode::u64_from_index(bytes.len()),
    }];
    bytes.extend_from_slice(member);
    let named_end = cadmpeg_core::decode::u64_from_index(visibility_stream().0.len());
    let end = cadmpeg_core::decode::u64_from_index(bytes.len());
    bytes.extend_from_slice(&named[visibility_stream().0.len()..]);
    for record in &mut metadata.records[1..] {
        record.bulk_offset = record.bulk_offset - named_end + end;
    }
    metadata.types[0].version = 16;
    metadata.types[1].version = member_version;
    (bytes, metadata)
}

fn listed_stream(collections: &[(u64, &[u64])]) -> (Vec<u8>, crate::metastream::MetaStream) {
    let mut member = listed_member(None, 0, 1, "");
    member[4..7].copy_from_slice(b"257");
    unnamed_stream(&member, 3, collections)
}

#[test]
fn an_unnamed_container_of_each_version_reads_the_member_that_its_version_lays_out() {
    let (listed, listed_types) = listed_stream(&[]);
    let mut member = member(1, 1);
    member[4..7].copy_from_slice(b"257");
    let (contained, contained_types) = unnamed_stream(&member, 4, &[]);
    for version in OLDER_CONTAINER_VERSIONS {
        for (bytes, metadata, ordinal) in [
            (&listed, &listed_types, 5),
            (&contained, &contained_types, 1),
        ] {
            let mut metadata = metadata.clone();
            metadata.types[0].version = version;
            let (visibilities, losses) = decode_with_losses(bytes, &metadata);
            let [(ENTITY_SUFFIX, visibility)] = visibilities.as_slice() else {
                panic!("version {version}: {visibilities:?}");
            };
            assert_eq!(visibility.stream_ordinal.get(), ordinal);
            assert!(visibility.visible);
            assert!(past_the_assumed_version(losses).iter().all(|loss| {
                loss.code != crate::loss::F3dLossCode::SketchContainerUndecoded.kind()
            }));
        }
    }
}

#[test]
fn a_current_container_with_a_member_of_version_3_stays_unread() {
    let (mut bytes, mut metadata) = visibility_stream();
    let mut listed = listed_member(None, 0, 1, "Outline");
    listed[4..7].copy_from_slice(b"257");
    bytes.truncate(bytes.len() - member(1, 1).len());
    bytes.extend_from_slice(&listed);
    metadata.types[1].version = 3;
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert!(visibilities.is_empty());
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SketchContainerUndecoded.kind()
    );
}

#[test]
fn an_older_container_with_a_name_past_the_limit_stays_unread() {
    let mut member = listed_member(None, 0, 1, &"n".repeat(257));
    member[4..7].copy_from_slice(b"257");
    let (bytes, metadata) = unnamed_stream(&member, 3, &[]);
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert!(visibilities.is_empty());
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SketchContainerUndecoded.kind()
    );
}

#[test]
fn a_listed_sketch_belongs_to_the_one_collection_that_lists_it() {
    use crate::loss::F3dLossCode::SketchMembershipConflict;
    for (collections, bound, conflicts) in [
        (vec![(300, vec![ENTITY_SUFFIX])], Some(300), 0),
        (vec![(300, vec![])], None, 0),
        (vec![(300, vec![ENTITY_SUFFIX, ENTITY_SUFFIX])], None, 1),
        (
            vec![(300, vec![ENTITY_SUFFIX]), (400, vec![ENTITY_SUFFIX])],
            None,
            1,
        ),
    ] {
        let borrowed: Vec<_> = collections
            .iter()
            .map(|(id, members)| (*id, members.as_slice()))
            .collect();
        let (bytes, metadata) = listed_stream(&borrowed);
        let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
        assert_eq!(
            visibilities[0]
                .1
                .ordinal_collection
                .map(std::num::NonZeroU64::get),
            bound
        );
        let losses = past_the_assumed_version(losses);
        assert_eq!(losses.len(), conflicts, "{losses:?}");
        assert!(losses
            .iter()
            .all(|loss| loss.code == SketchMembershipConflict.kind()));
    }
}

#[test]
fn a_listed_sketch_of_a_folder_belongs_to_the_collection_of_the_folder() {
    let (mut bytes, mut metadata) = listed_stream(&[(300, &[500])]);
    append_folder(&mut bytes, &mut metadata, "", 0, 8);
    let (visibilities, _) = decode_with_losses(&bytes, &metadata);
    assert_eq!(
        visibilities[0]
            .1
            .ordinal_collection
            .map(std::num::NonZeroU64::get),
        Some(300)
    );
}

#[test]
fn a_folder_that_two_collections_list_keeps_its_listed_sketch_in_its_parent() {
    let (mut bytes, mut metadata) = listed_stream(&[(300, &[500]), (400, &[500])]);
    append_folder(&mut bytes, &mut metadata, "", 0, 8);
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert_eq!(
        visibilities[0]
            .1
            .ordinal_collection
            .map(std::num::NonZeroU64::get),
        Some(300)
    );
    let conflict = crate::loss::F3dLossCode::SketchMembershipConflict.kind();
    assert_eq!(
        losses.iter().filter(|loss| loss.code == conflict).count(),
        1
    );
}

#[test]
fn an_unnamed_container_needs_its_second_record() {
    let (bytes, mut metadata) = listed_stream(&[]);
    metadata.secondary_records.clear();
    let (visibilities, losses) = decode_with_losses(&bytes, &metadata);
    assert!(visibilities.is_empty());
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::SketchContainerUndecoded.kind()
    );
}

/// `collection_stream_version` with the property block of the last collection
/// replaced by an empty one.
fn with_an_empty_block(
    mut bytes: Vec<u8>,
    metadata: crate::metastream::MetaStream,
) -> (Vec<u8>, crate::metastream::MetaStream) {
    let block = usize::try_from(metadata.records.last().unwrap().bulk_offset).unwrap()
        + crate::layout::sketch_ordinal_collection_prefix::LEN;
    let properties =
        cadmpeg_f3d_native::bytes::property_block::PropertyBlock::read(&bytes, block).unwrap();
    assert_eq!(properties.count(), 1);
    let end = properties.end();
    bytes.splice(block..end, [0]);
    (bytes, metadata)
}

#[test]
fn an_older_stream_can_store_a_memberless_collection_with_an_empty_property_block() {
    for (members, given_up_records) in [([].as_slice(), 0), ([ENTITY_SUFFIX].as_slice(), 1)] {
        let (bytes, metadata) = listed_stream(&[(300, &[ENTITY_SUFFIX]), (301, members)]);
        let (bytes, metadata) = with_an_empty_block(bytes, metadata);
        let (visibilities, losses, given_up) = decode_with_given_up(&bytes, &metadata);
        assert_eq!(visibilities.len(), 1);
        assert_eq!(given_up.len(), given_up_records, "{given_up:?}");
        assert!(past_the_assumed_version(losses).is_empty());
    }
    for version in [3, 4] {
        let (bytes, metadata) =
            collection_stream_version(300, &[(300, &[ENTITY_SUFFIX]), (301, &[])], version);
        let (bytes, metadata) = with_an_empty_block(bytes, metadata);
        let (_, _, given_up) = decode_with_given_up(&bytes, &metadata);
        assert_eq!(given_up.len(), 1, "version {version}: {given_up:?}");
    }
}

#[test]
fn a_container_lists_the_records_that_follow_the_name_of_its_member() {
    for name in ["", "Outline"] {
        let mut listed = listed_member(None, 0, 1, name);
        let mut contained = member(1, 1);
        crate::test_support::lp_utf16(&mut contained, name);
        push_records(&mut contained, false);
        for (member, version) in [(&mut listed, 3), (&mut contained, 4)] {
            member[4..7].copy_from_slice(b"257");
            let (bytes, metadata) = unnamed_stream(member, version, &[]);
            let frames =
                crate::design::decode::meta::design_primary_frames(&bytes, &metadata).unwrap();
            let offsets = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
            let containers = older_containers(&bytes, &metadata, &frames, &offsets);
            assert_eq!(
                record_indices(&containers[&ENTITY_SUFFIX]),
                [210, 211],
                "version {version}, name {name:?}"
            );
        }
    }
}
