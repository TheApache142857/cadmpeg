// SPDX-License-Identifier: Apache-2.0
//! The poses of the states before a new component that can move others.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, View};
use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponentRow;

use crate::loss::F3dLossCode;

/// The later of two new components gets a row before the project step of a
/// single design file.
#[test]
fn a_new_component_whose_group_has_a_row_leaves_the_earlier_poses_assumed() {
    let bytes = include_bytes!("../../../../../corpus/f3d/occurrence_moved_uncaptured.f3d");
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
    for has_row in [false, true] {
        crate::test_support::with_decode_context(|ctx| {
            let design = DecodeArena::new();
            let mut buffers = crate::container::ProjectionBuffers {
                design: &design,
                breps: BTreeMap::new(),
                solved: BTreeMap::new(),
            };
            let root = View::over_retained(bytes);
            let scan = crate::container::scan_for_projection(ctx, root, &mut buffers).unwrap();
            let mut prepared =
                super::super::start_standalone(ctx, token, &scan, &mut buffers, false).unwrap();
            let [_, later] = prepared.decoded.records.new_components() else {
                panic!("two new components")
            };
            assert!(later.rows.is_empty());
            if has_row {
                later.rows.push(DesignNewComponentRow {
                    locator_record_index: 1,
                    matrix: None,
                });
            }
            let decoded =
                super::super::finish_standalone(ctx, token, bytes, prepared, false).unwrap();
            let assumed = F3dLossCode::HistoryStatePosesAssumed.kind();
            let mut losses = decoded.body.losses.iter();
            assert_eq!(losses.any(|loss| loss.code == assumed), has_row);
        });
    }
}
