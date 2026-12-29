// SPDX-License-Identifier: Apache-2.0
//! `Component Insert` scopes and the occurrence placements that they name, by
//! the type versions that select their members, and the native validator's
//! check of each reading.

use cadmpeg_core::decode::u64_from_index;

use crate::test_support::component_insert_frames::{
    fixture, insert_carrier, push_scope, read, Form, TargetForm, ATTRIBUTED, CARRIER, IDENTITY,
    MATRIX_FORM, MOVED, OCCURRENCE_KEY, RELATION, ROLE, SCOPE, TRANSFORM,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

/// The type versions of the scope and of the occurrence base, the spelling of
/// the source reference, and the inline types of local references.
const GENERATIONS: [(u32, u32, TargetForm, bool); 5] = [
    (1, 5, TargetForm::Document, false),
    (1, 6, TargetForm::Document, true),
    (1, 6, TargetForm::Occurrence, false),
    (2, 6, TargetForm::Occurrence, false),
    (3, 11, TargetForm::Occurrence, false),
];

fn form(scope_version: u32, typed: bool, marked: bool, matrix: Option<[[f64; 4]; 4]>) -> Form {
    Form {
        leading_word: scope_version != 1,
        marked,
        typed,
        matrix,
        tail: if typed { 196 } else { 88 },
    }
}

fn paired_frame_rejected(
    mut scope: DesignParameterScope,
    construction: cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentInsertConstruction,
    relation_at: u64,
) -> bool {
    use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::ComponentInsert(
        slot,
    ) = scope.payload_mut()
    {
        slot.construction = Some(construction);
    }
    let stream = "f3d:Design/BulkStream.dat";
    let scope_id = scope.id.clone();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    {
        let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
        native.design_record_headers.extend([
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#20"),
                record_index: 20,
                class_tag: "304".to_owned().try_into().unwrap(),
                byte_offset: relation_at,
            },
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#30"),
                record_index: 30,
                class_tag: scope.class_tag.clone(),
                byte_offset: scope.byte_offset(),
            },
        ]);
        native.design_parameter_scopes.push(scope);
    }
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).unwrap()
    });
    findings.iter().any(|finding| {
        finding.entity.as_deref() == Some(scope_id.as_str())
            && finding.check == cadmpeg_ir::report::check::Check::NativeLinks
            && finding.rule == cadmpeg_ir::rule_name!("f3d/validate.native-constant")
    })
}

#[test]
fn the_type_versions_select_the_members_of_an_insert() {
    for (scope_version, base, target, typed) in GENERATIONS {
        for (marked, matrix) in [
            (false, None),
            (true, None),
            (false, Some(TRANSFORM)),
            (true, Some(TRANSFORM)),
        ] {
            let carrier = insert_carrier(CARRIER, base, target, ROLE, matrix);
            let (bytes, scope, relation_at) =
                fixture(&carrier, form(scope_version, typed, marked, matrix));
            let versions = (Some(scope_version), Some(base));
            let (reading, assumed) = read(&bytes, &scope, versions);
            let construction = reading.construction.expect("the insert reads");
            assert!(reading.placement.is_none());
            assert_eq!(assumed, versions != (Some(3), Some(11)), "{versions:?}");
            assert_eq!(construction.relation_record_index, RELATION);
            assert_eq!(construction.carrier_record_index, CARRIER);
            assert_eq!(construction.occurrence_identity, Some(IDENTITY));
            assert_eq!(construction.neutron_role, ROLE);
            assert_eq!(
                construction.occurrence_key.as_ref().unwrap().value.as_str(),
                OCCURRENCE_KEY
            );
            let at_end = |tail: usize| u64_from_index(carrier.len() - tail);
            let role_at = 2 * ROLE.len() + 12;
            assert_eq!(construction.neutron_role_offset, at_end(role_at));
            assert_eq!(
                construction.carrier_transform_offset(),
                matrix.map(|_| at_end(role_at + 4 + 4 + 128))
            );
            assert_eq!(
                construction.transform_offset(),
                matrix.map(|_| scope.reference_count_offset() - 3 - 76 - 128)
            );
            assert_eq!(
                construction.transform().rows(),
                matrix.unwrap_or(crate::xref::IDENTITY_ROWS)
            );

            let (unversioned, assumed) = read(&bytes, &scope, (None, None));
            assert_eq!(unversioned.construction.as_ref(), Some(&construction));
            assert!(assumed);
            assert!(!paired_frame_rejected(scope, construction, relation_at));
        }
    }
}

#[test]
fn an_insert_with_the_members_of_another_version_reads_and_is_assumed() {
    let attributed =
        [TargetForm::Occurrence, TargetForm::Document].map(|target| (3, ATTRIBUTED, target, false));
    for (scope_version, base, target, typed) in GENERATIONS.into_iter().chain(attributed) {
        for matrix in [None, Some(TRANSFORM)] {
            let carrier = insert_carrier(CARRIER, base, target, ROLE, matrix);
            let (bytes, scope, _) = fixture(&carrier, form(scope_version, typed, true, matrix));
            let stated = read(&bytes, &scope, (Some(scope_version), Some(base))).0;
            assert!(stated.construction.is_some());
            for versions in [
                (scope_version, 5),
                (scope_version, 6),
                (scope_version, 11),
                (1, base),
                (2, base),
                (3, base),
                (9, 9),
            ] {
                let (reading, assumed) = read(&bytes, &scope, (Some(versions.0), Some(versions.1)));
                assert_eq!(reading.construction, stated.construction, "{versions:?}");
                assert_eq!(
                    assumed,
                    versions != (3, 11) || base != 11,
                    "{scope_version} and {base} as {versions:?}"
                );
            }
        }
    }
}

#[test]
fn a_form_that_differs_from_the_corpus_document_is_assumed() {
    let versions = (Some(3), Some(11));
    let corpus = |target| insert_carrier(CARRIER, 11, target, ROLE, Some(TRANSFORM));
    let is_assumed = |carrier: &[u8], form: Form| {
        let (bytes, scope, _) = fixture(carrier, form);
        let (reading, assumed) = read(&bytes, &scope, versions);
        assert!(reading.construction.is_some());
        assumed
    };
    let occurrence = corpus(TargetForm::Occurrence);
    assert!(!is_assumed(&occurrence, MATRIX_FORM));
    assert!(is_assumed(&corpus(TargetForm::Document), MATRIX_FORM));
    for tail in [76, 77, 78, 87] {
        assert!(is_assumed(
            &occurrence,
            Form {
                tail,
                ..MATRIX_FORM
            }
        ));
    }
    assert!(is_assumed(
        &occurrence,
        Form {
            typed: true,
            tail: 196,
            ..MATRIX_FORM
        }
    ));
}

#[test]
fn an_unreadable_occurrence_placement_leaves_the_insert_at_its_own_frame() {
    let mut carrier = insert_carrier(CARRIER, 11, TargetForm::Occurrence, ROLE, None);
    let owner_marker = carrier.len() - 11;
    carrier[owner_marker] = 0;
    let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
    let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
    assert!(reading.construction.is_none() && !assumed);
    let placement = reading.placement.unwrap();
    assert_eq!(placement.carrier_record_index, Some(CARRIER));
    assert_eq!(placement.transform().rows(), TRANSFORM);
}

#[test]
fn the_target_numbers_of_one_source_document_can_differ() {
    let carrier = insert_carrier(CARRIER, 11, TargetForm::Document, ROLE, Some(TRANSFORM));
    let target = 159_u64.to_le_bytes();
    let first = carrier
        .windows(target.len())
        .position(|window| window == target)
        .unwrap();
    let mut other = carrier.clone();
    other[first] += 1;
    for carrier in [carrier, other] {
        let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
        let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
        assert_eq!(reading.construction.unwrap().neutron_role, ROLE);
        assert!(assumed);
    }
}

#[test]
fn a_path_element_before_the_last_can_be_another_reference() {
    let carrier = insert_carrier(CARRIER, 11, TargetForm::Occurrence, ROLE, Some(TRANSFORM));
    let count_at = 11 + 8 + 1;
    let mut nested = carrier.clone();
    nested[count_at] = 2;
    let mut element = crate::test_support::local_reference(77);
    element.extend_from_slice(&5_u32.to_le_bytes());
    nested.splice(count_at + 4..count_at + 4, element);
    let (bytes, scope, _) = fixture(&nested, MATRIX_FORM);
    let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
    assert_eq!(reading.construction.unwrap().neutron_role, ROLE);
    assert!(assumed);
}

#[test]
fn an_occurrence_placement_with_another_path_or_flag_is_assumed() {
    let carrier = insert_carrier(CARRIER, 11, TargetForm::Occurrence, ROLE, Some(TRANSFORM));
    let path_at = 11 + 8;
    let element_at = path_at + 1 + 4;
    let block = [11, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0];
    let after_element = carrier
        .windows(block.len())
        .position(|window| window == block)
        .unwrap();
    let mut without_path = carrier.clone();
    without_path.splice(path_at..after_element + 4, [0]);
    let mut null_element = carrier.clone();
    null_element.splice(element_at..after_element, [0]);
    let mut second_flag = carrier.clone();
    second_flag[after_element + block.len() - 1] = 1;
    for (carrier, expected) in [
        (carrier, false),
        (without_path, true),
        (null_element, true),
        (second_flag, true),
    ] {
        let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
        let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
        assert_eq!(reading.construction.unwrap().neutron_role, ROLE);
        assert_eq!(assumed, expected);
    }
}

#[test]
fn a_scope_with_a_property_is_read_and_assumed() {
    let carrier = insert_carrier(CARRIER, 11, TargetForm::Occurrence, ROLE, Some(TRANSFORM));
    let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
    let scope_at = usize::try_from(scope.byte_offset()).unwrap();
    let table_at = usize::try_from(scope.reference_count_offset()).unwrap();
    let mut prologue = bytes[scope_at + 11..table_at - 3].to_vec();
    let mut entry = Vec::new();
    crate::test_support::lp_ascii(&mut entry, "key");
    crate::test_support::lp_ascii(&mut entry, "IntrinsicMetaTypeuint64");
    entry.extend_from_slice(&7_u64.to_le_bytes());
    prologue[10] = 1;
    prologue.splice(14..14, entry);
    let mut bytes = bytes[..scope_at].to_vec();
    let reference = crate::test_support::local_reference(u64::from(RELATION));
    let (scope, _) = push_scope(&mut bytes, *b"388", &prologue, &reference, 88);
    let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
    assert_eq!(reading.construction.unwrap().transform().rows(), TRANSFORM);
    assert!(assumed);
}

#[test]
fn an_occurrence_placement_with_another_member_form_is_assumed() {
    const OTHER_TYPE: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let carrier = insert_carrier(CARRIER, 11, TargetForm::Occurrence, ROLE, Some(TRANSFORM));
    let find = |bytes: &[u8]| {
        let found = carrier.windows(bytes.len()).position(|it| it == bytes);
        found.unwrap()
    };
    let mut inline_type = Vec::new();
    crate::test_support::lp_ascii(&mut inline_type, OTHER_TYPE);
    let name_at = 11 + 4;
    let block_at = find(&[11, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]) + 4;
    let metadata_at = find(&[1, 17, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    let owner_type_at = carrier.len() - 2;

    let mut named = carrier.clone();
    named.splice(name_at..name_at + 4, [2, 0, 0, 0, b'a', b'b']);
    let mut without_block = carrier.clone();
    without_block.splice(block_at..block_at + 5, [0]);
    let mut null_metadata = carrier.clone();
    null_metadata[metadata_at + 1] = 0;
    let mut typed_metadata = carrier.clone();
    let after_target = metadata_at + 9;
    typed_metadata.splice(after_target..after_target, inline_type.clone());
    let mut typed_owner = carrier.clone();
    typed_owner.splice(owner_type_at..owner_type_at, inline_type);
    let component = b"E03784ED-5E19-4E14-B9F2-3B07017018CD";
    let mut other_component = carrier.clone();
    for at in 0..carrier.len() - component.len() {
        if carrier[at..].starts_with(component) {
            other_component[at..at + component.len()].copy_from_slice(OTHER_TYPE.as_bytes());
        }
    }
    for (form, changed) in [
        ("instance name", named),
        ("absent property block", without_block),
        ("null metadata", null_metadata),
        ("typed metadata", typed_metadata),
        ("typed owner", typed_owner),
        ("other component type", other_component),
    ] {
        let (bytes, scope, _) = fixture(&changed, MATRIX_FORM);
        let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
        let construction = reading.construction.expect(form);
        assert_eq!(construction.neutron_role, ROLE, "{form}");
        assert!(construction.occurrence_key.is_some(), "{form}");
        assert!(assumed, "{form}");
    }
}

/// A carrier that ends in no known member still names its source document.
#[test]
fn a_carrier_without_a_matrix_gives_the_link_name_of_its_source_and_is_assumed() {
    const LINK: &str = "b2231f72-46dc-40fa-b8e8-10cd208d7df8_urn:adsk:test";
    let mut carrier = Vec::new();
    crate::test_support::indexed_header(&mut carrier, *b"334", CARRIER);
    carrier.extend_from_slice(&[0; 8]);
    carrier.push(1);
    carrier.extend_from_slice(&1_u32.to_le_bytes());
    carrier.extend(crate::test_support::typed_cross_document_reference(
        159,
        "E03784ED-5E19-4E14-B9F2-3B07017018CD",
        LINK,
    ));
    carrier.extend_from_slice(&11_u32.to_le_bytes());
    carrier.push(9);
    for matrix in [None, Some(TRANSFORM)] {
        let (bytes, scope, relation_at) = fixture(
            &carrier,
            Form {
                matrix,
                ..MATRIX_FORM
            },
        );
        let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
        let construction = reading.construction.unwrap();
        assert!(assumed && construction.occurrence_key.is_none());
        assert_eq!(construction.neutron_role, LINK);
        assert_eq!(construction.neutron_role_offset, 159);
        assert_eq!(construction.carrier_transform_offset(), None);
        assert!(!paired_frame_rejected(scope, construction, relation_at));
    }
}

/// The occurrence role follows the matrix; the link name of the source
/// document stands before it.
#[test]
fn the_role_after_a_matrix_goes_before_the_name_before_it() {
    const LINK: &str = "c3342a83-57ed-41fb-a9f9-21de319e8ea9";
    let mut carrier = Vec::new();
    crate::test_support::indexed_header(&mut carrier, *b"298", CARRIER);
    carrier.push(9);
    carrier.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(LINK).unwrap());
    carrier.extend_from_slice(&[0, 0]);
    let matrix = TRANSFORM.into_iter().flatten();
    carrier.extend(matrix.flat_map(f64::to_le_bytes));
    let second_header_at = carrier.len();
    let mut repeated = carrier.clone();
    carrier.extend_from_slice(&[0; 4]);
    crate::test_support::indexed_header(&mut repeated, *b"298", CARRIER);
    for carrier in [&mut carrier, &mut repeated] {
        carrier.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(ROLE).unwrap());
        carrier.extend_from_slice(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let (bytes, scope, _) = fixture(carrier, MATRIX_FORM);
        let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
        let construction = reading.construction.unwrap();
        assert_eq!(construction.neutron_role, ROLE);
        assert_eq!(
            construction.carrier_transform_offset(),
            Some(u64_from_index(second_header_at - 128))
        );
        assert!(assumed);
    }
}

/// A carrier that no member list closes, with the role after an equal matrix.
#[test]
fn a_role_after_an_equal_matrix_is_read_and_assumed() {
    let carrier = |matrices: usize| {
        let mut carrier = Vec::new();
        crate::test_support::indexed_header(&mut carrier, *b"298", CARRIER);
        carrier.push(9);
        let matrix_at = carrier.len();
        for _ in 0..matrices {
            let matrix = TRANSFORM.into_iter().flatten();
            carrier.extend(matrix.flat_map(f64::to_le_bytes));
        }
        let role_at = carrier.len() + 4;
        carrier.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(ROLE).unwrap());
        carrier.extend_from_slice(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        (carrier, matrix_at, role_at)
    };
    let (one, matrix_at, role_at) = carrier(1);
    let (bytes, scope, relation_at) = fixture(&one, MATRIX_FORM);
    let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
    let construction = reading.construction.unwrap();
    assert!(assumed && construction.occurrence_key.is_none());
    assert_eq!(construction.neutron_role, ROLE);
    assert_eq!(construction.neutron_role_offset, u64_from_index(role_at));
    assert_eq!(
        construction.carrier_transform_offset(),
        Some(u64_from_index(matrix_at))
    );
    assert!(!paired_frame_rejected(scope, construction, relation_at));

    for matrices in [0, 2] {
        let (bytes, scope, _) = fixture(&carrier(matrices).0, MATRIX_FORM);
        let reading = read(&bytes, &scope, (Some(3), Some(11))).0;
        assert!(reading.construction.is_none() && reading.placement.is_some());
    }
}

#[test]
fn a_moved_occurrence_keeps_the_insertion_frame_and_the_current_matrix() {
    for (scope_version, base, target, typed) in GENERATIONS {
        for (inserted, current) in [
            (Some(TRANSFORM), Some(MOVED)),
            (Some(TRANSFORM), None),
            (None, Some(MOVED)),
        ] {
            let carrier = insert_carrier(CARRIER, base, target, ROLE, current);
            let (bytes, scope, relation_at) =
                fixture(&carrier, form(scope_version, typed, true, inserted));
            let versions = (Some(scope_version), Some(base));
            let construction = read(&bytes, &scope, versions).0.construction.unwrap();
            assert_eq!(
                construction.transform().rows(),
                inserted.unwrap_or(crate::xref::IDENTITY_ROWS)
            );
            assert_eq!(construction.carrier_transform_offset(), None);
            assert_eq!(
                construction.current.map(|matrix| matrix.value.rows()),
                Some(current.unwrap_or(crate::xref::IDENTITY_ROWS))
            );
            assert_eq!(
                construction.current_transform().rows(),
                current.unwrap_or(crate::xref::IDENTITY_ROWS)
            );
            assert!(construction.carrier_moved());
            let wire = cadmpeg_core::serde_erase::json::to_value(&construction).unwrap();
            assert_eq!(
                construction,
                cadmpeg_core::serde_erase::json::from_value(wire).unwrap()
            );
            if let Some(matrix) = construction.current {
                let mut after_role = construction.clone();
                after_role.current.as_mut().unwrap().offset = construction.neutron_role_offset + 1;
                assert!(matrix.offset < construction.neutron_role_offset);
                assert!(paired_frame_rejected(
                    scope.clone(),
                    after_role,
                    relation_at
                ));
            }
            assert!(!paired_frame_rejected(scope, construction, relation_at));
        }
    }
}

#[test]
fn the_validator_refuses_a_matrix_that_the_frame_does_not_store() {
    for (scope_version, base, target, typed) in GENERATIONS {
        let carrier = insert_carrier(CARRIER, base, target, ROLE, Some(TRANSFORM));
        let (bytes, scope, relation_at) =
            fixture(&carrier, form(scope_version, typed, true, Some(TRANSFORM)));
        let construction = read(&bytes, &scope, (None, None)).0.construction.unwrap();
        let mut elsewhere = construction.clone();
        elsewhere.placement.as_mut().unwrap().scope.offset += 1;
        assert!(paired_frame_rejected(scope.clone(), elsewhere, relation_at));
        let mut after_role = construction;
        let role_at = after_role.neutron_role_offset;
        after_role.placement.as_mut().unwrap().carrier_offset = Some(role_at + 1);
        assert!(paired_frame_rejected(scope, after_role, relation_at));
    }
}

/// A cross-document reference ends with the role of the occurrence, and the
/// matrix follows it. A placement with another wrong member keeps that reading,
/// which states no occurrence key.
#[test]
fn each_member_of_the_prologue_and_of_the_occurrence_placement_is_checked() {
    for (scope_version, base, target, typed) in GENERATIONS {
        let carrier = insert_carrier(CARRIER, base, target, ROLE, Some(TRANSFORM));
        let (bytes, scope, _) =
            fixture(&carrier, form(scope_version, typed, true, Some(TRANSFORM)));
        let versions = (Some(scope_version), Some(base));
        let table = usize::try_from(scope.reference_count_offset()).unwrap();
        let reads = |at: usize, value: u8| {
            let mut changed = bytes.clone();
            changed[at] = value;
            let reading = read(&changed, &scope, versions).0;
            let has_key = reading
                .construction
                .map(|construction| construction.occurrence_key.is_some());
            (has_key, reading.placement.is_some())
        };
        for (at, value) in [(table - 1, 1), (table - 3 - 72, b'1')] {
            assert_eq!(reads(at, value), (Some(true), false), "scope byte {at}");
            let mut changed = bytes.clone();
            changed[at] = value;
            assert!(read(&changed, &scope, versions).1);
        }
        for (at, value) in [
            (table - 3 - 76 - 128 - 2, 0),
            (usize::try_from(scope.byte_offset()).unwrap() + 11, 1),
        ] {
            assert_eq!(reads(at, value), (None, false), "scope byte {at}");
        }
        let role_at = carrier.len() - 12 - 2 * ROLE.len();
        let (refused, other_target) = match target {
            TargetForm::Occurrence => ((None, true), (None, true)),
            TargetForm::Document => ((Some(false), false), (Some(true), false)),
        };
        for (at, value, expected) in [
            (role_at - 8, 1, refused),
            (carrier.len() - 12, 1, refused),
            (carrier.len() - 10, 0, refused),
            (24 + 1, 1, other_target),
        ] {
            assert_eq!(reads(at, value), expected, "{target:?} placement byte {at}");
        }
    }
}

#[test]
fn a_component_insert_names_one_relation_with_its_own_paired_header() {
    let carrier = insert_carrier(CARRIER, 11, TargetForm::Occurrence, ROLE, Some(TRANSFORM));
    let versions = (Some(3), Some(11));
    let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
    assert!(read(&bytes, &scope, versions).0.construction.is_some());
    let scope_at = usize::try_from(scope.byte_offset()).unwrap();

    let (repeated, repeated_scope, _) = fixture(&bytes[..scope_at], MATRIX_FORM);
    let (reading, _) = read(&repeated, &repeated_scope, versions);
    assert!(reading.construction.is_none());
    assert_eq!(reading.placement.unwrap().carrier_record_index, None);

    let mut other_pair = bytes;
    other_pair[scope_at - 4..scope_at].copy_from_slice(&99_u32.to_le_bytes());
    assert!(read(&other_pair, &scope, versions).0.construction.is_none());
}

#[test]
fn a_carrier_matrix_one_unit_in_the_last_place_away_states_the_scope_placement() {
    let mut nudged = TRANSFORM;
    nudged[0][3] = nudged[0][3].next_up();
    for (scope_version, base, target, typed) in GENERATIONS {
        let carrier = insert_carrier(CARRIER, base, target, ROLE, Some(nudged));
        let (bytes, scope, _) =
            fixture(&carrier, form(scope_version, typed, true, Some(TRANSFORM)));
        let construction = read(&bytes, &scope, (None, None)).0.construction.unwrap();
        assert!(construction.carrier_transform_offset().is_some());
    }
}

#[test]
fn a_frame_without_an_identity_flag_reads_its_matrix_at_offset_49() {
    let mut carrier = Vec::new();
    crate::test_support::indexed_header(&mut carrier, *b"298", CARRIER);
    let role_at = carrier.len() + 4;
    carrier.extend(cadmpeg_f3d_native::bytes::lp_utf16_bytes(ROLE).unwrap());
    carrier.extend_from_slice(&[0, 0]);
    let carrier_matrix_at = carrier.len();
    let matrix = TRANSFORM.into_iter().flatten().flat_map(f64::to_le_bytes);
    carrier.extend(matrix.clone());
    let (mut bytes, reference_scope, relation_at) =
        fixture(&carrier, form(1, false, true, Some(TRANSFORM)));
    bytes.truncate(usize::try_from(reference_scope.byte_offset()).unwrap());

    let mut prologue = vec![0; 14];
    prologue[9] = 1;
    prologue.extend_from_slice(&IDENTITY.to_le_bytes());
    prologue.extend_from_slice(&[0; 4]);
    let reference = crate::test_support::local_reference(u64::from(RELATION));
    prologue.extend_from_slice(&reference);
    prologue.push(1);
    prologue.extend(matrix);
    let tail = 88;
    prologue.resize(381 - (11 + 3 + 4 + reference.len() + 8 + 32 + tail), 0);
    let (scope, scope_at) = push_scope(&mut bytes, *b"388", &prologue, &reference, tail);
    assert_eq!(scope.record_index, SCOPE);
    assert_eq!(scope.canonical_name_frame_length(), Some(381));
    let (reading, assumed) = read(&bytes, &scope, (Some(3), Some(11)));
    assert!(assumed);
    let construction = reading.construction.unwrap();
    assert_eq!(
        construction.transform_offset(),
        Some(u64_from_index(scope_at + 49))
    );
    assert_eq!(construction.neutron_role_offset, u64_from_index(role_at));
    assert_eq!(
        construction.carrier_transform_offset(),
        Some(u64_from_index(carrier_matrix_at))
    );
    assert!(!paired_frame_rejected(scope, construction, relation_at));
}
