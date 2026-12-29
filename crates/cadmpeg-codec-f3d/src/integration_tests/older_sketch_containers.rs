// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose sketch container is registered with an older type
//! version.

use super::configuration_wire::replaced;
use super::decode;
use super::fusion_feature_owners::edited;
use crate::loss::F3dLossCode;
use crate::test_support::zip_fixture::with_scan;

const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
const TYPES: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/MetaStream.dat";
const SKETCH_CONTAINER: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";
const GEOMETRY_MEMBER: &str = "37AD519C-AFB3-4CE2-9E6D-E3269FC6CDB9";
const GEOMETRY_MEMBER_CONTAINER: usize = 37;

/// The design stream with the Sketch scope in the second component, so that
/// only the owner of the sketch gives the first one.
fn scope_in_the_other_component(design: &[u8]) -> Vec<u8> {
    let scope = |owner: u64| {
        let mut bytes = 429_u32.to_le_bytes().to_vec();
        bytes.extend([0; 8]);
        bytes.push(1);
        bytes.extend(owner.to_le_bytes());
        bytes.extend([0; 2]);
        bytes
    };
    edited(design, &scope(225), &scope(288))
}

#[test]
fn an_older_sketch_keeps_its_component_and_validates() {
    let archive = include_bytes!("../../../../corpus/f3d/combine_cross_component.f3d");
    let (design, types) = with_scan(archive, |scan| {
        (
            scan.entry_bytes(DESIGN).unwrap().to_vec(),
            scan.entry_bytes(TYPES).unwrap().to_vec(),
        )
    });
    let meta = crate::metastream::parse(&types, TYPES).unwrap();
    let row = meta
        .types
        .iter()
        .find(|row| row.is_type(SKETCH_CONTAINER))
        .unwrap();
    let design = scope_in_the_other_component(&design);
    let mut unresolved = design.clone();
    for sketch in row.entities.values() {
        let member = meta
            .secondary_records
            .iter()
            .find(|record| record.entity_id == *sketch)
            .unwrap();
        let at = usize::try_from(member.bulk_offset).unwrap() + GEOMETRY_MEMBER_CONTAINER;
        unresolved[at..at + 8].copy_from_slice(&999_999_u64.to_le_bytes());
    }
    let member_row = meta
        .types
        .iter()
        .find(|row| row.is_type(GEOMETRY_MEMBER))
        .unwrap();
    for (version, member_version, design, in_first_component, assumed, undecoded) in [
        (18, 4, &design, true, 0, false),
        (17, 4, &design, true, 1, false),
        (9, 4, &design, true, 1, false),
        (18, 4, &unresolved, false, 0, false),
        (17, 4, &unresolved, true, 1, false),
        (18, 3, &design, true, 0, true),
        (18, 3, &unresolved, true, 0, true),
        (17, 3, &design, true, 0, true),
        (8, 4, &design, true, 0, true),
    ] {
        let mut types = types.clone();
        for (row, version) in [(row, version), (member_row, member_version)] {
            let at = usize::try_from(row.version_offset).unwrap();
            types[at..at + 4].copy_from_slice(&u32::to_le_bytes(version));
        }
        let archive = replaced(&replaced(archive, DESIGN, design), TYPES, &types);
        let result = decode(archive);
        let ir = result.ir();
        let count = |code: F3dLossCode| {
            let losses = &result.report().losses;
            losses
                .iter()
                .filter(|loss| loss.code == code.kind())
                .count()
        };
        assert_eq!(
            count(F3dLossCode::SketchContainerVersionAssumed),
            assumed,
            "version {version}"
        );
        assert_eq!(
            count(F3dLossCode::SketchContainerUndecoded) > 0,
            undecoded,
            "version {version}"
        );
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str().ends_with(":429"))
            .expect("the Sketch feature");
        let first = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.source_name.as_deref() == Some("Comp1"))
            .expect("Comp1");
        assert_eq!(
            feature.component.as_ref() == Some(&first.id),
            in_first_component,
            "version {version}"
        );
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, ir).expect("validate the native namespace")
        });
        assert!(findings.is_empty(), "version {version}: {findings:#?}");
    }
}
