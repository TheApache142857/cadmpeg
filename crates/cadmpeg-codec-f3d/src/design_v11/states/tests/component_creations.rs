// SPDX-License-Identifier: Apache-2.0
//! The state after an item that creates a component occurrence and stores
//! no history state, where every history tiles its chain.

use super::super::{
    adopt_creations, creates_component, creations_assumed, fit_ceiling, plan, tiled, Kind,
};
use super::{bound, design, heads, histories, walk, Stored};
use crate::loss::F3dLossCode;

/// The root history, with states 2 and 3.
fn root() -> Stored {
    Stored {
        name: "BREP.root.smbh",
        states: &[2, 3],
    }
}

/// The history of the new component, with states 2 and 3.
fn part() -> Stored {
    Stored {
        name: "BREP.part.smbh",
        states: &[2, 3],
    }
}

/// The items of the saved form: a root Extrude, the new component, the
/// component's Extrude.
fn saved_form() -> Vec<Kind> {
    vec![bound(0, 3, Some(2)), Kind::NoState, bound(1, 3, Some(2))]
}

#[test]
fn a_new_component_between_tiled_histories_takes_the_state_before_it() {
    let design = design(&["root", "create", "part"], "part", Vec::new());
    let two = [root(), part()];
    let (mut entries, _) = walk(&design, saved_form(), &two);
    let histories = histories(&two);
    let heads = heads(&histories);
    let adopted = adopt_creations(&mut entries, &heads, &histories, &[1], true);
    assert_eq!(adopted, [(1, 0)]);
    assert_eq!(entries[1].kind, bound(0, 3, Some(3)));
    let names = two.iter().map(|stored| stored.name).collect::<Vec<_>>();
    let plan = plan(&entries, &heads, &names);
    assert!(plan.gaps.is_empty() && plan.stop.is_none(), "{plan:?}");
    assert!(plan.planned.iter().any(|planned| planned.entry == 1));
    let [loss] = creations_assumed(&design.scope.definition, &entries, &histories, &adopted)
        .try_into()
        .expect("one loss");
    assert_eq!(
        loss.code,
        F3dLossCode::HistoryComponentCreationStateAssumed.kind()
    );
    assert!(
        loss.message
            .contains("is taken to be state 3 of BREP.root.smbh"),
        "{}",
        loss.message
    );
}

#[test]
fn a_new_component_in_an_untiled_history_keeps_its_note() {
    let design = design(&["root", "create", "part"], "part", Vec::new());
    let gap = [
        Stored {
            name: "BREP.root.smbh",
            states: &[2, 3, 4, 5],
        },
        part(),
    ];
    let (mut entries, _) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::NoState, bound(1, 3, Some(2))],
        &gap,
    );
    let histories = histories(&gap);
    let heads = heads(&histories);
    assert!(!tiled(&entries, &heads, &histories));
    assert!(adopt_creations(&mut entries, &heads, &histories, &[1], true).is_empty());
    assert_eq!(entries[1].kind, Kind::NoState);
}

#[test]
fn items_whose_stored_states_do_not_meet_do_not_tile() {
    let design = design(&["root", "create", "later"], "later", Vec::new());
    let stored = [Stored {
        name: "BREP.root.smbh",
        states: &[2, 3, 4, 5],
    }];
    let (entries, _) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::NoState, bound(0, 5, Some(4))],
        &stored,
    );
    let histories = histories(&stored);
    assert!(!tiled(&entries, &heads(&histories), &histories));
}

#[test]
fn a_history_whose_states_no_item_holds_does_not_tile() {
    let design = design(&["root", "create", "part"], "part", Vec::new());
    let stored = [root(), part()];
    let (entries, _) = walk(
        &design,
        vec![bound(0, 3, Some(2)), Kind::NoState, Kind::NoState],
        &stored,
    );
    let histories = histories(&stored);
    assert!(!tiled(&entries, &heads(&histories), &histories));
}

#[test]
fn an_item_with_no_scope_tail_breaks_the_tiling() {
    let design = design(&["root", "create", "part", "late"], "late", Vec::new());
    let (entries, _) = walk(
        &design,
        vec![
            bound(0, 3, Some(2)),
            Kind::NoState,
            bound(1, 3, Some(2)),
            Kind::Tailless,
        ],
        &[root(), part()],
    );
    let histories = histories(&[root(), part()]);
    assert!(!tiled(&entries, &heads(&histories), &histories));
}

#[test]
fn a_new_component_before_every_bound_item_keeps_its_note() {
    let design = design(&["create", "root", "part"], "part", Vec::new());
    let (mut entries, _) = walk(
        &design,
        vec![Kind::NoState, bound(0, 3, Some(2)), bound(1, 3, Some(2))],
        &[root(), part()],
    );
    let histories = histories(&[root(), part()]);
    let heads = heads(&histories);
    assert!(adopt_creations(&mut entries, &heads, &histories, &[0], true).is_empty());
}

#[test]
fn an_item_that_creates_no_component_keeps_its_note() {
    let design = design(&["root", "position", "part"], "part", Vec::new());
    let two = [root(), part()];
    let (mut entries, _) = walk(&design, saved_form(), &two);
    let histories = histories(&two);
    let heads = heads(&histories);
    assert!(adopt_creations(&mut entries, &heads, &histories, &[], true).is_empty());
    assert_eq!(entries[1].kind, Kind::NoState);
}

#[test]
fn a_scope_with_a_member_that_has_no_entry_keeps_the_note() {
    let design = design(&["root", "create", "part"], "part", Vec::new());
    let two = [root(), part()];
    let (mut entries, _) = walk(&design, saved_form(), &two);
    let histories = histories(&two);
    let heads = heads(&histories);
    assert!(adopt_creations(&mut entries, &heads, &histories, &[1], false).is_empty());
}

#[test]
fn a_new_component_at_the_current_position_keeps_main_s_reading() {
    let design = design(&["root", "create"], "create", Vec::new());
    let stored = [root()];
    let (mut entries, _) = walk(&design, vec![bound(0, 3, Some(2)), Kind::NoState], &stored);
    let histories = histories(&stored);
    let heads = heads(&histories);
    assert!(entries[1].current);
    assert!(adopt_creations(&mut entries, &heads, &histories, &[1], true).is_empty());
}

fn operation(text: &str) -> cadmpeg_ir::design::feature::FeatureOperation {
    serde_json::from_str(text).expect("a feature operation")
}

/// A `Place` of one occurrence whose `f3d:item_kind` source setting is `kind`.
fn place(kind: &str) -> cadmpeg_ir::design::feature::FeatureOperation {
    operation(&format!(
        r#"{{"kind": "place", "value": {{"occurrence": "f3d:model:occurrence#1", "constraints": [], "native_options": {{}}, "source_settings": {{"f3d:item_kind": {{"kind": "text", "value": {{"kind": "literal", "value": "{kind}"}}}}}}}}}}"#
    ))
}

#[test]
fn a_native_or_lowered_new_component_creates_a_component() {
    assert!(creates_component(&operation(
        r#"{"kind": "native", "value": {"kind": "f3d:NewComponent", "native_options": {}, "source_settings": {}}}"#
    )));
    assert!(creates_component(&place("NewComponent")));
}

#[test]
fn another_placement_creates_no_component() {
    assert!(!creates_component(&place("Component Insert")));
    assert!(!creates_component(&operation(
        r#"{"kind": "native", "value": {"kind": "f3d:Paste", "native_options": {}, "source_settings": {}}}"#
    )));
}

/// The adoptions of the creations `creations` among the items `names` of
/// the root and part histories, whose kinds are `kinds`.
fn adopted(names: &[&str], kinds: Vec<Kind>, creations: &[usize]) -> Vec<(usize, usize)> {
    let design = design(names, names[names.len() - 1], Vec::new());
    let two = [root(), part()];
    let (mut entries, _) = walk(&design, kinds, &two);
    let histories = histories(&two);
    adopt_creations(
        &mut entries,
        &heads(&histories),
        &histories,
        creations,
        true,
    )
}

#[test]
fn an_unread_item_before_the_new_component_keeps_its_note() {
    let kinds = vec![
        bound(0, 3, Some(2)),
        Kind::NoState,
        Kind::NoState,
        bound(1, 3, Some(2)),
    ];
    assert!(adopted(&["root", "paste", "create", "part"], kinds, &[2]).is_empty());
}

#[test]
fn a_stateless_item_before_the_new_component_is_passed_over() {
    let kinds = || {
        vec![
            bound(0, 3, Some(2)),
            Kind::NoState,
            Kind::NoState,
            bound(1, 3, Some(2)),
        ]
    };
    let names = ["root", "group", "create", "part"];
    assert_eq!(adopted(&names, kinds(), &[2]), [(2, 0)]);
    assert!(adopted(&names, kinds(), &[1]).is_empty());
}

#[test]
fn a_bound_item_is_not_adopted() {
    assert!(adopted(&["root", "create", "part"], saved_form(), &[0]).is_empty());
}

/// Whether the histories `stored` tile through the items of the kinds
/// `kinds`.
fn tiles(stored: &[Stored], kinds: Vec<Kind>) -> bool {
    let names = ["root", "create", "part"];
    let design = design(&names[..kinds.len()], names[kinds.len() - 1], Vec::new());
    let (entries, _) = walk(&design, kinds, stored);
    let histories = histories(stored);
    tiled(&entries, &heads(&histories), &histories)
}

#[test]
fn a_history_whose_first_item_starts_above_its_lowest_state_does_not_tile() {
    let low = Stored {
        name: "BREP.part.smbh",
        states: &[1, 2, 3],
    };
    assert!(tiles(&[root(), part()], saved_form()));
    assert!(!tiles(&[root(), low], saved_form()));
}

#[test]
fn an_item_with_no_preceding_state_after_another_does_not_tile() {
    let kinds = vec![bound(0, 3, Some(2)), Kind::NoState, bound(0, 3, None)];
    assert!(!tiles(&[root()], kinds));
}

#[test]
fn an_unresolved_or_ambiguous_item_breaks_the_tiling() {
    let ambiguous = Kind::Ambiguous {
        state: 3,
        stored: vec![0, 1],
        previous: Some(2),
        contested: None,
    };
    let design = design(&["root", "create", "part"], "part", Vec::new());
    let two = [root(), part()];
    let histories = histories(&two);
    let heads = heads(&histories);
    for kind in [Kind::Unresolved("not placed".to_owned()), ambiguous] {
        let (mut entries, _) = walk(&design, saved_form(), &two);
        assert!(tiled(&entries, &heads, &histories));
        entries[2].kind = kind;
        assert!(!tiled(&entries, &heads, &histories));
    }
}

#[test]
fn adoptions_that_pass_the_state_chain_ceiling_are_given_back() {
    let design = design(&["root", "create", "part"], "part", Vec::new());
    let two = [root(), part()];
    let (mut entries, _) = walk(&design, saved_form(), &two);
    let histories = histories(&two);
    let heads = heads(&histories);
    let mut adopted = adopt_creations(&mut entries, &heads, &histories, &[1], true);
    fit_ceiling(&mut entries, &mut adopted, 3, 3);
    assert_eq!(adopted, [(1, 0)]);
    fit_ceiling(&mut entries, &mut adopted, 4, 3);
    assert!(adopted.is_empty());
    assert_eq!(entries[1].kind, Kind::NoState);
}
