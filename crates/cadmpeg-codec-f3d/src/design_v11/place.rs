// SPDX-License-Identifier: Apache-2.0
//! Component placements and component patterns in the v11 design layer
//! (§6.7).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::assembly::{ComponentInstance, ComponentPattern, Place, PlaceSet};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::body::Source;
use super::joint::Places;
use super::records::Records;
use crate::design::features::{composed_name_loss, stored_name};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponent;
use cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferMode;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_ir::design::construction::{kinds, Construction, PostStep};
use cadmpeg_ir::design::ops::assembly::PlacementBase;

/// A new-component group that names an occurrence, and the place of its item.
struct Naming<'a> {
    group: &'a DesignNewComponent,
    position: usize,
    /// The item is not suppressed and stands before the rollback position.
    is_active: bool,
}

/// The group whose item creates the occurrence that `namings` name. That is the
/// only group. Of several, it is the first one, if its item is active and it
/// alone has neither rows nor a set step flag. All placements of an occurrence
/// must be members of one ordered container, so this needs a single timeline.
fn creator<'a>(namings: &[Naming<'a>], containers: &[Container]) -> Option<&'a DesignNewComponent> {
    if let [only] = namings {
        return Some(only.group);
    }
    let [_] = containers else {
        return None;
    };
    let is_plain = |group: &DesignNewComponent| {
        group.rows.is_empty() && !group.no_result && !group.rolled_back
    };
    let first = namings.iter().min_by_key(|naming| naming.position)?;
    let plain = namings.iter().filter(|naming| is_plain(naming.group));
    (first.is_active && is_plain(first.group) && plain.count() == 1).then_some(first.group)
}

pub(super) fn creations(
    features: &mut [Feature],
    containers: &[Container],
    items: &BTreeMap<FeatureId, (String, u64)>,
    records: &Records,
    places: &Places<'_>,
    spanned: &BTreeSet<ProductDefinitionId>,
    losses: &mut Vec<LossNote>,
) -> HashMap<FeatureId, OccurrenceId> {
    let Some(item_kind) = NonBlankString::new("NewComponent") else {
        return HashMap::new();
    };
    let mut carriers = HashMap::new();
    for carrier in &records.design_component_occurrences {
        if let Some(stream) = native_stream(&carrier.id) {
            cadmpeg_core::decode::insert_unique(
                &mut carriers,
                (stream, carrier.record_index),
                carrier,
            );
        }
    }
    let mut occurrences = HashMap::new();
    for occurrence in places.occurrences {
        if let Some(native) = occurrence.native_ref.as_ref() {
            cadmpeg_core::decode::insert_unique(&mut occurrences, native.as_str(), occurrence);
        }
    }
    let mut groups = HashMap::new();
    for group in &records.design_new_components {
        if let Some(stream) = native_stream(&group.id) {
            cadmpeg_core::decode::insert_unique(
                &mut groups,
                (stream, u64::from(group.record_index)),
                group,
            );
        }
    }
    let scopes = records
        .design_parameter_scopes
        .iter()
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    let members = containers.iter().flat_map(|container| {
        let members = match container {
            Container::Ordered { members, .. } => members.as_slice(),
            Container::Unordered { .. } | Container::Unstated { .. } => &[],
        };
        let built = container.built().map_or(members.len(), <[Member]>::len);
        members
            .iter()
            .enumerate()
            .map(move |(at, member)| (member, at < built))
    });
    let listed = members
        .enumerate()
        .filter_map(|(position, (member, is_built))| match member {
            Member::Feature(id) => Some((id, (position, is_built))),
            Member::Container(_) => None,
        })
        .collect::<HashMap<_, _>>();
    let mut existing = HashSet::new();
    for feature in features.iter() {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        if let Some(placed) = &scope.placed_occurrences {
            existing.extend(placed.occurrences.iter().skip(seed_count(scope)).cloned());
        }
    }
    let mut candidates = HashMap::new();
    let mut placed = HashMap::<OccurrenceId, Vec<Naming<'_>>>::new();
    for feature in features.iter() {
        let Some(&(position, is_built)) = listed.get(&feature.id) else {
            continue;
        };
        let Some((stream, record)) = items.get(&feature.id) else {
            continue;
        };
        let Some(Some(group)) = groups.get(&(stream.as_str(), *record)) else {
            continue;
        };
        let FeatureOperation::Native { kind, .. } = &feature.definition.operation else {
            continue;
        };
        if kind.as_str() != "f3d:NewComponent" {
            continue;
        }
        let Some(Some(carrier)) = carriers.get(&(stream.as_str(), group.occurrence_record_index))
        else {
            continue;
        };
        let Some(Some(occurrence)) = occurrences.get(carrier.id.as_str()) else {
            continue;
        };
        if existing.contains(&occurrence.id)
            || !places
                .owner(&occurrence.id)
                .is_some_and(|owner| spanned.contains(owner))
        {
            continue;
        }
        let is_suppressed = !matches!(feature.suppressed, None | Some(Dimension::Literal(false)));
        placed
            .entry(occurrence.id.clone())
            .or_default()
            .push(Naming {
                group,
                position,
                is_active: is_built && !is_suppressed,
            });
        candidates.insert(
            feature.id.clone(),
            (stream.as_str(), group, carrier, occurrence.id.clone()),
        );
    }
    let creators = placed
        .iter()
        .filter_map(|(occurrence, namings)| Some((occurrence, creator(namings, containers)?)))
        .collect::<HashMap<_, _>>();
    candidates.retain(|_, (_, group, _, occurrence)| {
        creators
            .get(occurrence)
            .is_some_and(|creator| creator.id == group.id)
    });
    for feature in features.iter() {
        let Some((_, creator, _, occurrence)) = candidates.get(&feature.id) else {
            continue;
        };
        let others = placed[occurrence]
            .iter()
            .map(|naming| naming.group.id.as_str())
            .filter(|group| *group != creator.id)
            .collect::<Vec<_>>();
        if !others.is_empty() {
            losses.push(F3dLossCode::HistoryNewComponentFormAssumed.note(format!(
                "new-component groups {} name the occurrence that group {} names also; they store rows or a set step flag, and the earlier item of the group without them is taken to create the occurrence (DR-4065C).",
                others.join(", "),
                creator.id
            )));
        }
    }
    let by_feature = features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let mut moves = HashMap::new();
    let mut ambiguous = std::collections::HashSet::new();
    for feature in features.iter() {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        let Some(intent) = scope.occurrence_transfer_intent.as_ref() else {
            continue;
        };
        if scope.kind_name() != "CutPaste" || !intent.valid_for_scope(scope) {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(index) = intent.occurrence_record_index else {
            continue;
        };
        let local = carriers
            .get(&(stream, index))
            .and_then(|carrier| *carrier)
            .filter(|carrier| {
                intent
                    .component_record_index
                    .is_none_or(|component| component == carrier.component_record_index)
            })
            .map(|carrier| carrier.id.as_str());
        let external = records
            .xref_references
            .iter()
            .filter(|reference| {
                reference.placement_source.as_ref().is_some_and(|source| {
                    source.stream == stream && source.carrier_record_index == u64::from(index)
                })
            })
            .map(|reference| reference.id.as_str());
        let mut joined = local
            .into_iter()
            .chain(external)
            .filter_map(|native| occurrences.get(native).and_then(|occurrence| *occurrence))
            .filter(|occurrence| {
                places
                    .owner(&occurrence.id)
                    .is_some_and(|owner| spanned.contains(owner))
            });
        match (joined.next(), joined.next()) {
            (Some(occurrence), None) => {
                moves.insert(feature.id.clone(), occurrence.id.clone());
            }
            (Some(_), Some(_)) => {
                ambiguous.insert(feature.id.clone());
            }
            (None, _) => {}
        }
    }
    for container in containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        let mut earlier = HashMap::new();
        for member in members {
            let Member::Feature(id) = member else {
                continue;
            };
            if let Some((stream, _, carrier, occurrence)) = candidates.get(id) {
                earlier.insert(
                    (*stream, carrier.record_index),
                    (carrier.component_record_index, occurrence),
                );
                continue;
            }
            let Some((stream, _)) = items.get(id) else {
                continue;
            };
            let Some(feature) = by_feature.get(id) else {
                continue;
            };
            let Some(scope) = feature
                .native_ref
                .as_ref()
                .and_then(|id| scopes.get(id.as_str()))
            else {
                continue;
            };
            let Some(intent) = scope.occurrence_transfer_intent.as_ref() else {
                continue;
            };
            if native_stream(&scope.id) != Some(stream.as_str())
                || scope.kind_name() != "CutPaste"
                || intent.mode != DesignOccurrenceTransferMode::Reparent
                || !intent.valid_for_scope(scope)
            {
                continue;
            }
            let Some(occurrence_index) = intent.occurrence_record_index else {
                continue;
            };
            let Some((component, occurrence)) = earlier.get(&(stream.as_str(), occurrence_index))
            else {
                continue;
            };
            if intent.component_record_index == Some(*component) && !ambiguous.contains(id) {
                match moves.get(id) {
                    None => {
                        moves.insert(id.clone(), (*occurrence).clone());
                    }
                    Some(existing) if existing == *occurrence => {}
                    Some(_) => {
                        moves.remove(id);
                        ambiguous.insert(id.clone());
                    }
                }
            }
        }
    }
    drop(by_feature);
    for feature in features {
        let Some((_, group, _, occurrence)) = candidates.get(&feature.id) else {
            continue;
        };
        feature.definition.operation = FeatureOperation::Place(Box::new(Place {
            source_settings: NativeOptions::from([(
                cadmpeg_ir::codec_name!("f3d:item_kind"),
                NativeOption::Text(Dimension::Literal(item_kind.clone())),
            )]),
            ..Place::new(occurrence.clone())
        }));
        feature.native_ref = cadmpeg_ir::native::native_record_id(group.id.clone());
    }
    moves
}

fn component_name(definition: &ProductDefinition) -> Option<&str> {
    let stored = definition.source_name.as_deref();
    let document = match &definition.storage {
        Storage::File { document, .. } | Storage::External(document) => document,
        Storage::Embedded => return stored,
    };
    let path = document.path.as_ref().map(NonBlankString::as_str);
    definition
        .label
        .as_deref()
        .filter(|label| path != Some(*label))
        .or(stored)
}

pub(super) fn names(
    features: &mut [Feature],
    occurrences: &[Occurrence],
    definitions: &[ProductDefinition],
    records: &Records,
    losses: &mut Vec<LossNote>,
) {
    let scopes = records
        .design_parameter_scopes
        .iter()
        .filter(|scope| {
            matches!(
                scope.kind_name(),
                "Component Insert" | "CopyPaste" | "CutPaste"
            ) && stored_name(scope).is_none()
        })
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    if scopes.is_empty() {
        return;
    }
    let occurrences = occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect::<HashMap<_, _>>();
    let definitions = definitions
        .iter()
        .filter_map(|definition| Some((&definition.id, component_name(definition)?)))
        .collect::<HashMap<_, _>>();
    let ordinals = records
        .design_component_occurrences
        .iter()
        .map(|carrier| (carrier.id.as_str(), carrier.occurrence_ordinal()))
        .chain(records.xref_references.iter().filter_map(|reference| {
            Some((
                reference.id.as_str(),
                crate::xref::instance_ordinal(reference)?,
            ))
        }))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        let shown = match &feature.definition.operation {
            FeatureOperation::Place(place) => {
                occurrences.get(&place.occurrence).and_then(|occurrence| {
                    occurrence.name.clone().or_else(|| {
                        let ordinal = ordinals.get(occurrence.native_ref.as_ref()?.as_str())?;
                        let definition = definitions.get(&occurrence.prototype)?;
                        Some(format!("{definition}:{ordinal}"))
                    })
                })
            }
            _ => None,
        };
        if let Some(shown) = shown {
            feature.name = Some(format!("{} {shown}", scope.source_kind_name()));
        }
        losses.push(composed_name_loss(
            scope,
            feature.name.as_deref().unwrap_or_default(),
        ));
    }
}

pub(super) fn place(source: &mut Source<'_>) -> Option<FeatureOperation> {
    if source.scope.kind_name() == "CutPaste" {
        let intent = source.scope.occurrence_transfer_intent.as_ref()?;
        let mut options = NativeOptions::new();
        for (name, value) in [
            (
                "source_owner",
                intent.source_owner_component_record_index.map(u64::from),
            ),
            (
                "target_owner",
                intent.target_owner_component_record_index.map(u64::from),
            ),
        ] {
            if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
                let key =
                    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
                options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
            }
        }
        for (name, transform) in [
            (
                cadmpeg_ir::codec_name!("f3d:source_world_transform_cm"),
                intent.source_transform,
            ),
            (
                cadmpeg_ir::codec_name!("f3d:target_transform_cm"),
                intent.target_transform,
            ),
        ] {
            let Some(transform) = transform else { continue };
            let rows = transform
                .rows()
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|value| {
                            FiniteReal::new(value)
                                .map(|value| NativeOption::Real(Dimension::Literal(value)))
                        })
                        .collect::<Option<Vec<_>>>()
                        .map(NativeOption::List)
                })
                .collect::<Option<Vec<_>>>()?;
            options.insert(name, NativeOption::List(rows));
        }
        if let Some(collection) = intent.target_owner_collection_record_index {
            options.insert(
                cadmpeg_ir::codec_name!("f3d:target_owner_collection"),
                NativeOption::Integer(Dimension::Literal(i64::from(collection))),
            );
        }
        if let Some(occurrence) = source.cut_occurrence {
            if intent.source_transform.is_none() {
                source.unread.push("the earlier placement (DR-1193)");
            }
            let placement = intent.target_transform.and_then(|matrix| {
                let transform = crate::design::components::neutral_affine(matrix)?;
                let mut placement = Construction::<kinds::Frame>::default();
                placement.after.push(PostStep::Fixed(transform));
                Some(placement)
            });
            if placement.is_none() {
                source.unread.push("the target placement");
            } else {
                options.remove(&cadmpeg_ir::codec_name!("f3d:target_transform_cm"));
            }
            return Some(FeatureOperation::Place(Box::new(Place {
                base: placement.as_ref().map(|_| PlacementBase::Parent),
                placement,
                native_options: options,
                source_settings: NativeOptions::from([(
                    cadmpeg_ir::codec_name!("f3d:item_kind"),
                    NativeOption::Text(Dimension::Literal(NonBlankString::new("CutPaste")?)),
                )]),
                ..Place::new(occurrence.clone())
            })));
        }
        let mode = match intent.mode {
            cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Copy => "copy",
            cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Reparent => "reparent",
        };
        options.insert(
            cadmpeg_ir::codec_name!("f3d:mode"),
            NativeOption::Text(Dimension::Literal(NonBlankString::new(mode)?)),
        );
        for (name, value) in [
            ("relation", intent.relation_record_index.map(u64::from)),
            ("occurrence", intent.occurrence_record_index.map(u64::from)),
            ("component", intent.component_record_index),
        ] {
            if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
                let key =
                    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
                options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
            }
        }
        source.unread.push(if intent.source_transform.is_some() {
            "the transferred occurrence"
        } else {
            "the transferred occurrence and earlier placement"
        });
        return Some(FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:CutPaste"),
            marker: None,
            native_options: options,
            source_settings: NativeOptions::new(),
        });
    }
    let placed = source.scope.placed_occurrences.as_ref()?;
    let occurrences = placed
        .occurrences
        .iter()
        .filter(|occurrence| source.read.places_occurrence(occurrence))
        .cloned()
        .collect::<Vec<_>>();
    if occurrences.len() != placed.occurrences.len() {
        const COMPONENT: &str = "a placed component";
        if occurrences.is_empty() {
            source.unread.push(COMPONENT);
        } else {
            source.unstated(COMPONENT);
        }
    }
    let source_settings = NativeOptions::from([(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new(
            source.scope.kind_name(),
        )?)),
    )]);
    Some(match occurrences.as_slice() {
        [] => {
            let sources = placed.unjoined.len() + placed.occurrences.len();
            FeatureOperation::unresolved(if sources > 1 {
                OperationFamily::PlaceSet
            } else {
                OperationFamily::Place
            })
        }
        [occurrence] if placed.complete() => FeatureOperation::Place(Box::new(Place {
            source_settings,
            ..Place::new(occurrence.clone())
        })),
        _ => {
            let mut native_options = NativeOptions::new();
            if !placed.complete() {
                let records = placed
                    .unjoined
                    .iter()
                    .filter_map(|record| i64::try_from(*record).ok())
                    .map(|record| NativeOption::Integer(Dimension::Literal(record)))
                    .collect();
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:insert_members"),
                    NativeOption::List(records),
                );
            }
            FeatureOperation::PlaceSet(Box::new(PlaceSet {
                occurrences,
                native_options,
                source_settings,
                ..PlaceSet::new()
            }))
        }
    })
}

fn seed_count(scope: &DesignParameterScope) -> usize {
    match scope.payload() {
        DesignScopePayload::RPattern(_)
        | DesignScopePayload::RectangularPattern(_)
        | DesignScopePayload::CPattern(_)
        | DesignScopePayload::CircularPattern(_) => scope
            .component_pattern
            .as_ref()
            .map_or(1, |run| run.seeds.len().max(1)),
        _ => 0,
    }
}

fn seeds_and_copies(scope: &DesignParameterScope) -> (&[OccurrenceId], &[OccurrenceId], usize) {
    let seed_count = seed_count(scope).max(1);
    let (seeds, copies) = scope
        .placed_occurrences
        .as_ref()
        .and_then(|placed| placed.occurrences.split_at_checked(seed_count))
        .unwrap_or((&[], &[]));
    (seeds, copies, seed_count)
}

pub(super) fn instances(
    index: impl Fn(u32) -> Option<InstanceIndex>,
    source: &Source<'_>,
) -> Vec<ComponentInstance> {
    let (_, copies, seed_count) = seeds_and_copies(source.scope);
    (1..)
        .zip(copies.chunks_exact(seed_count))
        .filter(|(_, copies)| {
            copies
                .iter()
                .all(|copy| source.read.places_occurrence(copy))
        })
        .filter_map(|(position, copies)| {
            Some(ComponentInstance {
                occurrences: copies.to_vec(),
                ..ComponentInstance::new(index(position)?)
            })
        })
        .collect()
}

pub(super) fn pattern(
    layout: PatternLayout,
    instances: Vec<ComponentInstance>,
    native_options: NativeOptions,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const SEED: &str = "the seed component";
    let placed = source.scope.placed_occurrences.as_ref();
    let (seeds, _, seed_count) = seeds_and_copies(source.scope);
    let seeds = seeds
        .iter()
        .map(|seed| source.read.component(seed, source.component))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    let seeds = source.selection(seeds, SEED);
    let stored = placed.map_or(0, |placed| placed.occurrences.len() + placed.unjoined.len());
    if (instances.len() + 1) * seed_count < stored.max(2 * seed_count) {
        source.unstated("an instance of the pattern");
    }
    FeatureOperation::ComponentPattern(Box::new(ComponentPattern {
        instances,
        native_options,
        ..ComponentPattern::new(seeds, layout)
    }))
}

#[cfg(test)]
mod tests;
