// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{BesideOperation, Feature, FeatureOperation, FuzzyTolerance};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::design::ops::sketch::Sketch;
use cadmpeg_ir::design::options::{Boolean, LoopNesting, Targets};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::queries::timeline::Timelines;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::string_values::string_values;

use super::features::{self, Bodies, Sweep};
use super::parameters::Parameters;
use super::records::Records;
use super::sketch::{self, Members, SketchPlan};
use super::{local_settings, omitted_fields, unsupported};
use crate::loss::FreecadLossCode;
use crate::writer::synthesis::dropped;

pub(super) struct Plan<'a> {
    pub(super) sheet: Option<&'a Feature>,
    pub(super) parameters: Parameters,
    pub(super) steps: Vec<Step<'a>>,
}

/// Why a history has no `FreeCAD` form.
pub(super) struct Refused {
    /// The place of the refused feature in the timeline, or `None` where the
    /// history as a whole has no form.
    pub(super) at: Option<usize>,
    pub(super) error: CodecError,
}

pub(super) struct Step<'a> {
    pub(super) sketch_feature: &'a Feature,
    pub(super) sketch_label: Option<&'a str>,
    pub(super) body: usize,
    pub(super) sketch: SketchPlan,
    pub(super) sweep: Sweep,
    pub(super) feature: &'a Feature,
}

/// The one scope of `ir`, with the product that it builds. Each other product
/// is an external document without bodies, which no occurrence places.
fn scope(ir: &CadIr) -> Result<(&DesignScope, &ProductDefinition), CodecError> {
    let design = &ir.design;
    let [scope] = design.scopes.as_slice() else {
        return Err(unsupported("expected one scope"));
    };
    let (built, others): (Vec<_>, Vec<_>) = ir
        .model
        .product_definitions
        .iter()
        .partition(|definition| definition.id == scope.definition);
    let is_source = |definition: &&ProductDefinition| {
        matches!(definition.storage, Storage::External(_))
            && definition.bodies.is_empty()
            && definition.instance_bodies.is_empty()
    };
    let ([definition], true) = (built.as_slice(), others.iter().all(is_source)) else {
        return Err(unsupported("expected one product definition"));
    };
    if definition.unstated.is_some()
        || scope.unstated.is_some()
        || matches!(definition.storage, Storage::External(_))
        || definition.active == Some(false)
    {
        return Err(unsupported("unresolved or inactive product definition"));
    }
    if !ir.model.occurrences.is_empty()
        || !definition.occurrences.is_empty()
        || !scope.occurrences.is_empty()
        || !definition.instance_bodies.is_empty()
        || scope.current.iter().any(|state| !state.poses.is_empty())
    {
        return Err(unsupported("assembly occurrences and overrides"));
    }
    if !design.configurations.is_empty()
        || !design.arrangements.is_empty()
        || definition.generated_from.is_some()
        || scope.active_configuration.is_some()
        || !scope.active_arrangements.is_empty()
        || design.evaluations.iter().any(|e| e.configuration.is_some())
    {
        return Err(unsupported("configuration tables and arrangements"));
    }
    if !design.programs.is_empty()
        || !design.publications.is_empty()
        || !design.sheet_metal_rules.is_empty()
    {
        return Err(unsupported(
            "parameter programs, publications or sheet-metal rules",
        ));
    }
    if !design.spatial_sketches.is_empty()
        || !design.spatial_sketch_entities.is_empty()
        || !design.spatial_sketch_constraints.is_empty()
    {
        return Err(unsupported("spatial sketch"));
    }
    if let Some(id) = scope.unproduced.first() {
        return Err(unsupported(format!(
            "unproduced body {id} has no construction history"
        )));
    }
    Ok((scope, definition))
}

/// Whether the component of `feature`, its placement or an assembly puts it
/// elsewhere than in the frame of the product that `scope` builds.
fn is_placed_elsewhere(feature: &Feature, scope: &DesignScope) -> bool {
    let mut beside = feature.beside_operation(&feature.definition);
    let component = feature.component.as_ref();
    component.is_some_and(|component| component != &scope.definition)
        || beside.any(|beside| {
            matches!(
                beside,
                BesideOperation::Placement | BesideOperation::Assembly
            )
        })
}

/// The losses of the external documents beside the product `built`, and of the
/// links to them in the `frozen` features, which stand before the stored
/// geometry. `sketches` holds the sketches of these features that the file omits.
fn omit_documents(
    ir: &CadIr,
    built: &ProductDefinition,
    frozen: &[&Feature],
    sketches: &BTreeMap<&SketchId, (&Sketch, Members<'_>)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let code = FreecadLossCode::WriterRecordOmitted;
    let definitions = &ir.model.product_definitions;
    let sources: BTreeSet<&str> = definitions
        .iter()
        .filter(|definition| definition.id != built.id)
        .map(|definition| definition.id.as_str())
        .collect();
    if sources.is_empty() {
        return Ok(());
    }
    losses.extend(sources.iter().map(|source| {
        code.note("FCStd export omits an external document that no occurrence places.")
            .with_entity(*source)
    }));
    for feature in frozen {
        let mut is_linked = false;
        let mut visit = |text: &str| is_linked |= sources.contains(text);
        string_values(*feature, &mut visit)?;
        if let FeatureOperation::Sketch(id) = &feature.definition.operation {
            if let Some((sketch, members)) = sketches.get(id) {
                string_values(*sketch, &mut visit)?;
                for entity in &members.entities {
                    string_values(*entity, &mut visit)?;
                }
                for constraint in &members.constraints {
                    string_values(*constraint, &mut visit)?;
                }
            }
        }
        if is_linked {
            losses.push(
                code.note("FCStd export omits the link of a feature before the stored geometry to an external document.")
                    .with_entity(feature.id.as_str()),
            );
        }
    }
    Ok(())
}

pub(super) struct Entry<'a> {
    pub(super) feature: &'a Feature,
    body: Option<&'a ContainerId>,
}

fn history<'a>(
    ir: &'a CadIr,
    scope: &'a DesignScope,
    containers: &BTreeMap<&'a ContainerId, &'a Container>,
    features: &BTreeMap<&'a FeatureId, &'a Feature>,
    parameters: &Parameters,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Entry<'a>>, CodecError> {
    for parameter in &ir.design.parameters {
        if parameters.holds(&parameter.id) {
            omitted_fields(
                losses,
                parameter.id.as_str(),
                &[
                    (
                        parameter.name.is_some(),
                        "parameter name replaced by a cell alias",
                    ),
                    (parameter.owner.is_some(), "parameter owner"),
                    (parameter.position.is_some(), "display position"),
                    (parameter.comment.is_some(), "comment"),
                    (parameter.decimals.is_some(), "decimal places"),
                    (
                        parameter.value.is_some() && !parameters.holds_stored_value(&parameter.id),
                        "cached value",
                    ),
                    (parameter.unit.is_some(), "separate unit declaration"),
                    (parameter.tolerance.is_some(), "tolerance"),
                    (parameter.display.is_some(), "display override"),
                    (!parameter.native_options.is_empty(), "native options"),
                    (
                        local_settings(&parameter.source_settings).next().is_some(),
                        "source settings",
                    ),
                    (parameter.native_ref.is_some(), "native reference"),
                ],
            );
        }
        if let Some(ParameterOwner::Attribute(id)) = &parameter.owner {
            return Err(unsupported(format!(
                "parameter {} belongs to model attribute {id}",
                parameter.id
            )));
        }
    }
    let timeline = Timelines::new(&ir.design).of(scope);
    if let Some(problem) = timeline.problems.first() {
        return Err(CodecError::malformed(problem));
    }
    for held in &timeline.containers {
        match held.container {
            Container::Ordered {
                id,
                rollback: Some(Rollback::Before(member)),
                ..
            } => {
                return Err(unsupported(format!(
                    "container {id} is rolled back before {member:?}"
                )));
            }
            Container::Ordered {
                id,
                placement: Some(_),
                ..
            } => return Err(unsupported(format!("container {id} has a placement"))),
            Container::Ordered { .. } => {}
            Container::Unordered { members, .. } => {
                if members
                    .iter()
                    .any(|member| matches!(member, Member::Container(_)))
                {
                    return Err(unsupported("nested unordered group"));
                }
            }
            Container::Unstated { id, .. } => {
                return Err(unsupported(format!(
                    "container {id} has no execution order"
                )));
            }
        }
    }
    let mut ordered = Vec::with_capacity(timeline.features.len());
    for placed in &timeline.features {
        let id = placed.feature;
        let feature = *features
            .get(id)
            .ok_or_else(|| CodecError::malformed(format_args!("missing feature {id}")))?;
        if let (Container::Unordered { .. }, FeatureOperation::Extrude(extrude)) = (
            timeline.containers[placed.container].container,
            &feature.definition.operation,
        ) {
            if !matches!(extrude.output.boolean, Some(Boolean::NewBody)) {
                return Err(unsupported(format!(
                    "feature {id}: unordered group cannot resolve a Boolean target"
                )));
            }
        }
        let body = timeline
            .around(placed)
            .find_map(|(container, _)| match container {
                Container::Ordered {
                    id,
                    kind: OrderedKind::Body,
                    ..
                } => Some(id),
                _ => None,
            });
        ordered.push(Entry { feature, body });
    }
    if ordered.len() != features.len() || timeline.containers.len() != containers.len() {
        return Err(unsupported("feature or container outside the design scope"));
    }
    for group in &timeline.containers {
        if matches!(group.container, Container::Unordered { .. }) {
            ordered[group.features.clone()].sort_by_key(|entry| {
                matches!(
                    entry.feature.definition.operation,
                    FeatureOperation::Extrude(_)
                )
            });
        }
    }
    Ok(ordered)
}

fn selection_metadata<O: MemberOrder>(selection: &Selection<O>) -> bool {
    selection.native.is_some()
        || matches!(&selection.picks, Picks::Named(picks) if picks.as_slice().iter().any(|pick| pick.native.is_some() || pick.resolved.is_some() || pick.witness.is_some()))
}

/// The features of the one scope of `ir` in the order in which they build it.
pub(super) fn timeline<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
) -> Result<(&'a DesignScope, Vec<Entry<'a>>), CodecError> {
    let Records {
        containers,
        features,
        ..
    } = Records::read(ctx, ir)?;
    let (scope, _) = scope(ir)?;
    let parameters = Parameters::lower(&ir.design.parameters, &scope.definition, &mut Vec::new())?;
    let order = history(
        ir,
        scope,
        &containers,
        &features,
        &parameters,
        &mut Vec::new(),
    )?;
    Ok((scope, order))
}

/// Lowers the history of `ir`. Stored geometry of one body replaces the first
/// `stored` features.
pub(super) fn lower<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    stored: usize,
    losses: &mut Vec<LossNote>,
) -> Result<Plan<'a>, Refused> {
    let mut at = None;
    lower_each(ctx, ir, stored, &mut at, losses).map_err(|error| Refused { at, error })
}

/// [`lower`], with the place of the feature in hand in `at`.
fn lower_each<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    stored: usize,
    at: &mut Option<usize>,
    losses: &mut Vec<LossNote>,
) -> Result<Plan<'a>, CodecError> {
    let Records {
        containers,
        features,
        mut sketches,
    } = Records::read(ctx, ir)?;
    let (scope, definition) = scope(ir)?;
    let design = &ir.design;
    let parameters = Parameters::lower(&design.parameters, &scope.definition, losses)?;
    let order = history(ir, scope, &containers, &features, &parameters, losses)?;
    let mut available = BTreeMap::new();
    let mut lineage = Bodies::default();
    let mut steps = Vec::new();
    let mut sheet = None;
    let mut frozen = Vec::new();
    for (index, Entry { feature, body }) in order.into_iter().enumerate() {
        let id = &feature.id;
        *at = Some(index);
        if index < stored {
            if !matches!(
                feature.definition.operation,
                FeatureOperation::Spreadsheet(_)
            ) {
                frozen.push(feature);
            }
            match &feature.definition.operation {
                FeatureOperation::Sketch(sketch) => {
                    available.insert(sketch, (body, feature));
                    continue;
                }
                FeatureOperation::Spreadsheet(_) => {}
                _ => {
                    lineage.hold(id, body);
                    continue;
                }
            }
        }
        let refuse = |reason: &str| unsupported(format!("feature {id}: {reason}"));
        if !matches!(feature.suppressed, None | Some(Dimension::Literal(false))) {
            return Err(refuse("suppressed or conditional feature"));
        }
        if is_placed_elsewhere(feature, scope)
            || feature
                .beside_operation(&feature.definition)
                .any(|beside| match beside {
                    BesideOperation::Unstated | BesideOperation::DrivenBy => true,
                    BesideOperation::Placement | BesideOperation::Assembly => false,
                    BesideOperation::FuzzyTolerance(tolerance) => {
                        *tolerance != FuzzyTolerance::KernelDefault
                    }
                    BesideOperation::Refine(_) => false,
                })
        {
            return Err(refuse(
                "unresolved operands, placement, assembly context or custom tolerance",
            ));
        }
        omitted_fields(
            losses,
            id.as_str(),
            &[
                (feature.native_ref.is_some(), "feature native reference"),
                (feature.component.is_some(), "explicit component ownership"),
                (
                    feature.definition.fuzzy_tolerance.is_some(),
                    "explicit kernel tolerance setting",
                ),
                (
                    feature.definition.refine.is_some()
                        && !matches!(feature.definition.operation, FeatureOperation::Extrude(_)),
                    "refine setting",
                ),
            ],
        );
        match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => {
                if sketches.get(sketch).is_none_or(|(s, _)| &s.owner != id)
                    || available.insert(sketch, (body, feature)).is_some()
                {
                    return Err(refuse("unresolved sketch or conflicting owner"));
                }
            }
            FeatureOperation::Extrude(extrude) => {
                let context = |error: CodecError| match error {
                    CodecError::NotImplemented(reason) => refuse(&reason),
                    other => other,
                };
                let boundary;
                let (profile, region) = match features::profile(extrude).map_err(context)? {
                    PickTarget::Sketch(id) => (id, None),
                    PickTarget::SketchRegion { sketch, region } => (sketch, Some(region)),
                    PickTarget::SketchLoopRegion {
                        sketch,
                        outer,
                        holes,
                    } => {
                        let (source, _) = sketches
                            .get(sketch)
                            .ok_or_else(|| refuse("missing profile sketch"))?;
                        boundary = source.loop_region(*outer, holes).map_err(refuse)?;
                        (sketch, Some(&boundary))
                    }
                    _ => return Err(refuse("Extrude requires a sketch or sketch region")),
                };
                let Some((owner, sketch_feature)) = available.remove(profile) else {
                    return Err(refuse("missing, shared or out-of-order profile sketch"));
                };
                if is_placed_elsewhere(sketch_feature, scope) {
                    return Err(refuse(
                        "profile sketch with a placement or an assembly context",
                    ));
                }
                let (source, members) = sketches
                    .remove(profile)
                    .ok_or_else(|| refuse("missing profile sketch"))?;
                let (index, sweep) = lineage
                    .lower(id, body, extrude, source.plane.normal(), &parameters)
                    .map_err(context)?;
                let sketch_label = source.name.as_deref().or(sketch_feature.name.as_deref());
                if sketch_feature.name.is_some() && sketch_label != sketch_feature.name.as_deref() {
                    dropped(
                        losses,
                        sketch_feature.id.as_str(),
                        "feature name replaced by sketch name",
                    );
                }
                omitted_fields(
                    losses,
                    id.as_str(),
                    &[
                        (
                            region.is_some(),
                            "explicit profile boundary replaced by whole sketch",
                        ),
                        (
                            extrude.loops == Some(LoopNesting::EveryLevel),
                            "every-level nesting replaced by one-level nesting for a single loop",
                        ),
                        (
                            !extrude.native_options.is_empty(),
                            "native extrusion options",
                        ),
                        (
                            !extrude.direction_inputs().is_empty(),
                            "extrusion direction reference replaced by the sketch normal",
                        ),
                        (
                            selection_metadata(&extrude.profile),
                            "profile selection metadata",
                        ),
                        (
                            matches!(&extrude.output.boolean, Some(Boolean::Apply { targets: Some(Targets::Selected(selection)), .. }) if selection_metadata(selection)),
                            "cut selection metadata",
                        ),
                    ],
                );
                let sketch = sketch::lower(ir, source, members, region, &parameters, owner, losses)
                    .map_err(context)?;
                steps.push(Step {
                    body: index,
                    sketch,
                    sweep,
                    sketch_feature,
                    sketch_label,
                    feature,
                });
            }
            FeatureOperation::Spreadsheet(sheet_id) => {
                let [record] = design.spreadsheets.as_slice() else {
                    return Err(refuse("expected one parameter spreadsheet"));
                };
                let owner = ParameterOwner::Feature(id.clone());
                let owned: BTreeSet<_> = design
                    .parameters
                    .iter()
                    .filter(|p| p.owner.as_ref() == Some(&owner))
                    .map(|p| &p.id)
                    .collect();
                if sheet.is_some()
                    || &record.id != sheet_id
                    || record.cells().is_empty()
                    || record
                        .cells()
                        .iter()
                        .any(|cell| !owned.contains(&cell.parameter))
                {
                    return Err(refuse("unresolved spreadsheet or cell"));
                }
                parameters.report_sheet(record, losses);
                sheet = Some(feature);
            }
            operation => {
                let kind = match operation {
                    FeatureOperation::Native { kind, .. } => kind.to_string(),
                    FeatureOperation::Unresolved { family, .. } => format!("unresolved {family:?}"),
                    other => format!("{other:?}")
                        .split(['(', '{', ' '])
                        .next()
                        .unwrap_or("operation")
                        .to_owned(),
                };
                return Err(refuse(&format!("unsupported {kind}")));
            }
        }
    }
    *at = None;
    let mut replaced = BTreeMap::new();
    if stored > 0 {
        for (sketch, (_, owner)) in available {
            if let Some(record) = sketches.remove(sketch) {
                replaced.insert(sketch, record);
                dropped(
                    losses,
                    owner.id.as_str(),
                    "sketch of features that stored geometry replaces",
                );
            }
        }
    }
    if let Some(id) = sketches.keys().next() {
        return Err(unsupported(format!("sketch {id} has no sweep")));
    }
    if sheet.is_none() && !design.spreadsheets.is_empty() {
        return Err(unsupported("spreadsheet outside the history"));
    }
    let current: BTreeSet<_> = scope
        .current
        .iter()
        .flat_map(|state| &state.bodies)
        .collect();
    if current.len() > lineage.len()
        || ir.geometry.bodies.iter().any(|b| !current.contains(&b.id))
        || definition.bodies.iter().any(|id| !current.contains(id))
    {
        return Err(unsupported("body without a resolved history result"));
    }
    if steps.is_empty() && (parameters.is_empty() || stored > 0) {
        return Err(unsupported("empty construction history"));
    }
    dropped(
        losses,
        scope.definition.as_str(),
        "source scope roots and current state records replaced by PartDesign bodies",
    );
    omit_documents(ir, definition, &frozen, &replaced, losses)?;
    for container in &design.containers {
        dropped(
            losses,
            container.id().as_str(),
            "source container structure replaced by PartDesign groups",
        );
    }
    Ok(Plan {
        sheet,
        parameters,
        steps,
    })
}
