//! Native Horizon mods can depend on JEI and register the recipes of their machines.
use std::{collections::BTreeMap, sync::Mutex};

use mod_api::Identifier;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineCategory {
    /// A unique namespaced identifier owned by the registering mod.
    pub id: String,
    /// The recipe type Horizon loads from data packs for this machine.
    pub recipe_type: String,
    /// A translated title key, or a literal title when there is no matching translation.
    pub title: String,
    /// Ordered item IDs of the crafting stations, with the tab icon first.
    pub stations: Vec<String>,
    /// The Horizon menu type that handles transferring these recipes.
    pub transfer_menu: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistrationError {
    InvalidIdentifier,
    ConflictingCategory,
    EmptyTitle,
}

static MACHINES: Mutex<BTreeMap<String, MachineCategory>> = Mutex::new(BTreeMap::new());

/// Register during client setup, before the first inventory opens.
/// Repeating the same definition is allowed when a setup hook runs again.
pub fn register_machine(category: MachineCategory) -> Result<(), RegistrationError> {
    if [&category.id, &category.recipe_type]
        .into_iter()
        .chain(category.stations.iter())
        .chain(category.transfer_menu.iter())
        .any(|id| Identifier::parse_namespaced(id).is_none())
    {
        return Err(RegistrationError::InvalidIdentifier);
    }
    if category.title.trim().is_empty() {
        return Err(RegistrationError::EmptyTitle);
    }
    let mut machines = MACHINES.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(previous) = machines.get(&category.id) {
        if previous != &category {
            return Err(RegistrationError::ConflictingCategory);
        }
    } else {
        machines.insert(category.id.clone(), category);
    }
    Ok(())
}

pub(crate) fn machines() -> Vec<MachineCategory> {
    MACHINES
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .values()
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_identical_definitions_once_and_rejects_conflicts() {
        let machine = MachineCategory {
            id: "testmod:crusher".into(),
            recipe_type: "testmod:crushing".into(),
            title: "Crusher".into(),
            stations: vec!["testmod:crusher".into()],
            transfer_menu: Some("testmod:crusher".into()),
        };
        assert_eq!(register_machine(machine.clone()), Ok(()));
        assert_eq!(register_machine(machine.clone()), Ok(()));
        assert_eq!(
            register_machine(MachineCategory {
                title: "Other title".into(),
                ..machine
            }),
            Err(RegistrationError::ConflictingCategory)
        );
        assert_eq!(machines().len(), 1);
    }
}
