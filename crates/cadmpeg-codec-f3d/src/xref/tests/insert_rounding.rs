// SPDX-License-Identifier: Apache-2.0
//! Occurrence placements that an insertion and an external reference share.

use super::super::{
    component_insert_reference, occurrence_transforms_with_precedence, OccurrencePlacement,
};
use crate::test_support::component_insert_frames::{
    fixture, insert_carrier, read, Form, TargetForm, ATTRIBUTED, CARRIER, MATRIX_FORM, ROLE,
    TRANSFORM,
};
use crate::test_support::native_fixture::f3d_native;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

fn nudged() -> [[f64; 4]; 4] {
    let mut matrix = TRANSFORM;
    matrix[0][3] = matrix[0][3].next_up();
    matrix
}

#[test]
fn an_insertion_joins_the_reference_whose_matrix_differs_in_its_last_bit() {
    for matrix in [TRANSFORM, nudged()] {
        for (target, form) in [
            (TargetForm::Occurrence, MATRIX_FORM),
            (
                TargetForm::Document,
                Form {
                    typed: true,
                    tail: 196,
                    ..MATRIX_FORM
                },
            ),
        ] {
            let carrier = insert_carrier(CARRIER, 6, target, ROLE, Some(matrix));
            let (bytes, scope, _) = fixture(&carrier, form);
            let construction = read(&bytes, &scope, (None, None)).0.construction.unwrap();
            let document = super::document_with_placement(ROLE, carrier);
            let decoded = crate::F3dCodec
                .decode(
                    &mut std::io::Cursor::new(document),
                    &DecodeOptions::default(),
                )
                .unwrap();
            let references = f3d_native(decoded.ir()).xref_references;
            let stream = &references[0].placement_source.as_ref().unwrap().stream;
            assert!(
                component_insert_reference(&references, stream, &construction)
                    .unique()
                    .is_some()
            );
        }
    }
}

#[test]
fn the_insert_and_the_external_reference_read_one_carrier_alike() {
    for base in [5, 6, 11, ATTRIBUTED] {
        for target in [TargetForm::Occurrence, TargetForm::Document] {
            for matrix in [None, Some(TRANSFORM)] {
                let case = (base, target, matrix.is_some());
                let carrier = insert_carrier(CARRIER, base, target, ROLE, matrix);
                let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
                let inserted = read(&bytes, &scope, (None, None)).0.construction.unwrap();
                let records = super::super::indexed_records(&carrier);
                let placements = super::super::occurrence_placements(&carrier, &records, None);
                let [placement] = placements.as_slice() else {
                    panic!("{case:?}: {} placements", placements.len());
                };
                assert_eq!(
                    placement.carrier_record_index,
                    u64::from(inserted.carrier_record_index)
                );
                assert_eq!(
                    placement.link_names,
                    [inserted.neutron_role.clone()],
                    "{case:?}"
                );
                assert_eq!(
                    super::super::pose_rows(placement.transform),
                    inserted.current_transform().rows(),
                    "{case:?}"
                );
                if let Some(guid) = &placement.occurrence_guid {
                    assert_eq!(
                        Some(guid),
                        inserted.occurrence_key.as_ref().map(|key| &key.value)
                    );
                }
            }
        }
    }
}

#[test]
fn a_placement_that_differs_in_its_last_bit_keeps_the_direct_transform_once() {
    let placement = OccurrencePlacement {
        frame_bytes: Vec::new(),
        occurrence_guid: None,
        carrier_record_index: 10,
        owner: None,
        link_names: vec![ROLE.to_owned()],
        transform: Some(nudged()),
    };
    let direct = vec![(10, TRANSFORM)];
    let (selected, repeated) = occurrence_transforms_with_precedence(direct, &[placement], ROLE);
    assert_eq!(repeated, 1);
    assert_eq!(
        selected
            .iter()
            .map(|placement| placement.transform)
            .collect::<Vec<_>>(),
        [Some(nudged())]
    );
}

#[test]
fn two_matching_insert_references_return_ambiguous() {
    let carrier = insert_carrier(CARRIER, 6, TargetForm::Occurrence, ROLE, Some(TRANSFORM));
    let (bytes, scope, _) = fixture(&carrier, MATRIX_FORM);
    let construction = read(&bytes, &scope, (None, None)).0.construction.unwrap();
    let document = super::document_with_placement(ROLE, carrier);
    let decoded = crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(document),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut references = f3d_native(decoded.ir()).xref_references;
    references.push(references[0].clone());
    let stream = &references[0].placement_source.as_ref().unwrap().stream;
    assert!(matches!(
        component_insert_reference(&references, stream, &construction),
        super::super::InsertReferenceMatch::Ambiguous(_)
    ));
}
