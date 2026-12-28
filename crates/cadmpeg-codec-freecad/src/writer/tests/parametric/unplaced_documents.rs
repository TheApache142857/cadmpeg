// SPDX-License-Identifier: Apache-2.0
//! Histories beside an external document that no occurrence places.

use cadmpeg_ir::design::feature::{Link, StoredOrigin};
use cadmpeg_ir::design::ops::sketch::{Derivation, DerivationMode, EntityForm};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{DefinitionRef, OccurrencePath, PickContext, Picked};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{InstanceBodies, ProductDefinition, Storage};
use cadmpeg_ir::ExternalDocument;

use super::*;

/// An external document that no occurrence places changes neither a complete
/// history nor one behind a stored state, and a loss names it.
#[test]
fn an_unplaced_external_document_does_not_change_the_written_history() {
    for base in [authored_design(false), pocket_in_a_stored_pad()] {
        let mut source = ProductDefinition::new(
            "synthetic:test:product#source".try_into().unwrap(),
            Storage::External(ExternalDocument::default()),
        );
        source.label = Some("Source".to_owned());
        for first in [false, true] {
            let mut ir = base.clone();
            let definitions = &mut ir.model.product_definitions;
            let at = if first { 0 } else { definitions.len() };
            definitions.insert(at, source.clone());
            assert_eq!(xml_text(&encoded(&ir)), xml_text(&encoded(&base)));
            let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
            assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
            assert_eq!(omitted_entities(plan.report()), [source.id.as_str()]);
        }
    }
}

/// The entities that the losses of omitted records name.
fn omitted_entities(report: &ExportReport) -> Vec<&str> {
    let code = FreecadLossCode::WriterRecordOmitted.note("").code;
    let losses = report.losses.iter().filter(|loss| loss.code == code);
    losses.filter_map(|loss| loss.entity.as_deref()).collect()
}

/// Where the stored state replaces a feature with a link to an external
/// document, a loss names the document and another one names each feature.
#[test]
fn a_loss_names_a_frozen_feature_that_links_to_an_external_document() {
    let mut ir = pocket_in_a_stored_pad();
    let source: ProductDefinitionId = "synthetic:test:product#source".try_into().unwrap();
    ir.model.product_definitions.push(ProductDefinition::new(
        source.clone(),
        Storage::External(ExternalDocument::default()),
    ));
    let pad = design::feature_id("Pad");
    let bodies = ir.geometry.bodies.iter().map(|body| body.id.clone());
    let operation = FeatureOperation::Stored {
        bodies: Some(bodies.collect()),
        tessellations: Vec::new(),
        origin: StoredOrigin::Linked(Box::new(Link {
            document: Some(DefinitionRef::new(source.clone())),
            ..Link::new()
        })),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    };
    design::feature(&mut ir, "Pad").definition.operation = operation;
    let sketch = design::sketch_id("Sketch");
    let origin = PickTarget::Principal {
        entity: PrincipalEntity::Origin,
        container: None,
    };
    let context = PickContext::Definition(DefinitionRef::new(source.clone()));
    let pick = Picked {
        context: Some(context),
        ..Picked::new(origin)
    };
    let selection = || Selection::one(Anchor::Input, pick.clone());
    let option = || {
        let name = cadmpeg_ir::codec_name!("test:context");
        (name, NativeOption::Selection(selection()))
    };

    let mut in_sketch = ir.clone();
    let mut sketches = in_sketch.design.sketches.iter_mut();
    let record = sketches.find(|record| record.id == sketch).unwrap();
    record.native_options.extend([option()]);

    let mut in_constraint = ir.clone();
    let mut constraints = in_constraint.design.sketch_constraints.iter_mut();
    let record = constraints.find(|record| record.sketch == sketch).unwrap();
    record.native_options.extend([option()]);

    let mut in_entity = ir;
    let mut entities = in_entity.design.sketch_entities.iter_mut();
    let record = entities.find(|record| record.sketch == sketch).unwrap();
    record.definition = EntityDefinition::Defined {
        form: Box::new(EntityForm::Derived(Box::new(Derivation::new(
            DerivationMode::Project,
            Selection::one(Anchor::Input, pick.clone()),
        )))),
        solved: Some(design::line([0.0, 0.0], [10.0, 0.0])),
    };

    let profile = design::feature_id("Sketch");
    for ir in [in_sketch, in_constraint, in_entity] {
        let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
        assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());
        assert_eq!(
            omitted_entities(plan.report()),
            [source.as_str(), profile.as_str(), pad.as_str()]
        );
    }
}

/// A live pocket does not take a sketch before the stored geometry that states
/// a placement or another component.
#[test]
fn a_live_feature_does_not_use_a_stored_sketch_that_stands_elsewhere() {
    let mut ir = pocket_in_a_stored_pad();
    let members = design::members(&mut ir);
    let at = |members: &[Member], key: &str| {
        let member = Member::Feature(design::feature_id(key));
        members.iter().position(|other| *other == member).unwrap()
    };
    let (pad, sketch) = (at(members, "Pad"), at(members, "Sketch001"));
    members.swap(pad, sketch);
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    assert!(losses_of(plan.report(), "writer.history-omitted").is_empty());

    let mut placed = ir.clone();
    let placement = design::construction(Vec::new(), Some(frame_at_z(2.0)));
    design::feature(&mut placed, "Sketch001").placement = Some(Box::new(placement));
    expect_bodies_without_history(&placed);

    let source: ProductDefinitionId = "synthetic:test:product#source".try_into().unwrap();
    ir.model.product_definitions.push(ProductDefinition::new(
        source.clone(),
        Storage::External(ExternalDocument::default()),
    ));
    design::feature(&mut ir, "Sketch001").component = Some(source);
    expect_bodies_without_history(&ir);
}

/// A second product that the document builds is not left out of the history.
#[test]
fn bodies_are_written_where_another_product_is_not_an_unplaced_document() {
    let base = pocket_in_a_stored_pad();
    let id: ProductDefinitionId = "synthetic:test:product#other".try_into().unwrap();
    let mut embedded = base.clone();
    embedded
        .model
        .product_definitions
        .push(ProductDefinition::new(id.clone(), Storage::Embedded));
    expect_bodies_without_history(&embedded);

    let mut with_instance = base.clone();
    let mut other =
        ProductDefinition::new(id.clone(), Storage::External(ExternalDocument::default()));
    other
        .instance_bodies
        .push(InstanceBodies::new(OccurrencePath(Vec::new())));
    with_instance.model.product_definitions.push(other);
    expect_bodies_without_history(&with_instance);

    let mut with_body = base;
    let mut other = ProductDefinition::new(id, Storage::External(ExternalDocument::default()));
    other.bodies = std::mem::take(&mut with_body.model.product_definitions[0].bodies);
    with_body.model.product_definitions.push(other);
    expect_bodies_without_history(&with_body);
}
