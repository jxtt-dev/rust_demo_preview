//! Entity component names and the named component map.
//!
//! Groups the component structs by domain in `component/`.

mod entity;
mod player;
mod shared;
mod siege;
mod vehicle;
mod weapon;

pub(crate) use entity::{
    BuildingComponent, FlagsComponent, IoComponent, LockComponent, NetworkComponent,
    ParentComponent, ResourceComponent, SkinComponent, TransformComponent,
};
pub(crate) use entity::{PositionSource, RotationSource, TransformSpace};
pub(crate) use player::{
    AffiliationComponent, CombatComponent, EquipmentComponent, HeldItemComponent,
    InventoryComponent, MetabolismComponent, MiscComponent, ModelStateComponent, PlayerComponent,
    ProgressionComponent,
};
pub(crate) use shared::{Container, IoSlot, Item, Magazine, Modifier, MountPoint};
pub(crate) use siege::{
    BallistaComponent, BallistaGunComponent, BatteringRamComponent, CatapultComponent,
    MlrsComponent, SamSiteComponent,
};
pub(crate) use vehicle::{
    AttackHeliComponent, AttackHeliRocketsComponent, AttackHeliTurretComponent, BaseBoatComponent,
    BaseMountableComponent, BaseTrainComponent, BaseVehicleComponent, BikeComponent,
    CamperModuleComponent, CargoPlaneComponent, DieselEngineComponent,
    DiverPropulsionVehicleComponent, EngineStorageComponent, HelicopterComponent, HorseComponent,
    HotAirBalloonComponent, MiniCopterComponent, ModularCarComponent, ModularVehicleComponent,
    MotorBoatComponent, PlayerBoatComponent, SleepingBagCamperComponent, SmallEngineComponent,
    SnowmobileComponent, SteeringWheelComponent, SubmarineComponent, TrainEngineComponent,
    VehicleLiftComponent, VehicleModuleComponent,
};
pub(crate) use weapon::{
    BaseMeleeComponent, BaseProjectileComponent, DudExplosiveComponent, GunWeaponModComponent,
    HeldEntityComponent, MountedWeaponComponent, TimedExplosiveComponent,
};

use crate::contract::{ContractError, EntityKey, Req};
use crate::limits::{MAX_SAFE_INTEGER, MAX_STRING_BYTES};
use serde::{Deserialize, Deserializer, Serialize};

/// Spawn or patch context for component validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComponentContext {
    /// Spawn event; network component is required.
    Spawn,
    /// Patch event; network clear is rejected.
    Patch,
}

/// Per-component contract rules with default no-ops.
pub(crate) trait Component {
    /// Checks contract rules that serde cannot check. `path` is the dotted
    /// JSON path of this component.
    fn validate(&self, _path: &str, _context: ComponentContext) -> Result<(), ContractError> {
        Ok(())
    }
    /// Checks string byte limits; floats are checked by their deserializer.
    fn sweep(&self, _path: &str) -> Result<(), ContractError> {
        Ok(())
    }
    /// Lists resolved references to other entities.
    fn references(&self, out: &mut Vec<EntityKey>) {
        self.visit_links(&mut |resolved| {
            if let Some(key) = resolved.0 {
                out.push(key);
            }
        });
    }
    /// True when the component can carry entity references.
    const HAS_LINK: bool = false;
    /// Visits each resolved reference.
    fn visit_links(&self, _f: &mut impl FnMut(&Req<EntityKey>)) {}
    /// Visits each raw and resolved reference pair for link binding.
    fn visit_links_mut(&mut self, _f: &mut impl FnMut(u64, &mut Req<EntityKey>, u64, bool)) {}
    /// Sets the resolved link for a follower refresh; true when changed.
    fn set_link(&mut self, _slot: u64, _output: bool, _resolved: Option<EntityKey>) -> bool {
        false
    }
}

impl<T: Component> Component for Box<T> {
    fn validate(&self, path: &str, context: ComponentContext) -> Result<(), ContractError> {
        self.as_ref().validate(path, context)
    }
    fn sweep(&self, path: &str) -> Result<(), ContractError> {
        self.as_ref().sweep(path)
    }
    fn visit_links(&self, f: &mut impl FnMut(&Req<EntityKey>)) {
        self.as_ref().visit_links(f);
    }
    const HAS_LINK: bool = T::HAS_LINK;
    fn visit_links_mut(&mut self, f: &mut impl FnMut(u64, &mut Req<EntityKey>, u64, bool)) {
        self.as_mut().visit_links_mut(f);
    }
    fn set_link(&mut self, slot: u64, output: bool, resolved: Option<EntityKey>) -> bool {
        self.as_mut().set_link(slot, output, resolved)
    }
}

/// Implements link visitation and refresh for one raw/resolved field pair per slot.
///
/// Each pair names the raw identifier field and the resolved entity field; the
/// slot is the literal before the colon.
macro_rules! ordered_links {
    ($( $slot:literal : $raw:ident => $resolved:ident ),+ $(,)?) => {
        const HAS_LINK: bool = true;

        fn visit_links(&self, f: &mut impl FnMut(&Req<EntityKey>)) {
            $(
                f(&self.$resolved);
            )+
        }

        fn visit_links_mut(&mut self, f: &mut impl FnMut(u64, &mut Req<EntityKey>, u64, bool)) {
            $(
                let raw = self.$raw.0.map_or(0, |value| value.0);
                f(raw, &mut self.$resolved, $slot, false);
            )+
        }

        fn set_link(&mut self, slot: u64, _output: bool, resolved: Option<EntityKey>) -> bool {
            match slot {
                $(
                    $slot if self.$resolved.0 != resolved => {
                        self.$resolved = Req(resolved);
                        true
                    }
                )+
                _ => false,
            }
        }
    };
}

pub(crate) use ordered_links;

/// Rejects `null` for a component key; an absent key stays `None`.
fn de_present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

pub(crate) fn check_safe(value: u64, path: &str) -> Result<(), ContractError> {
    if value > MAX_SAFE_INTEGER {
        return Err(ContractError::range(path, "expected safe integer"));
    }
    Ok(())
}

pub(crate) fn check_reference(
    raw: Option<u64>,
    resolved: Option<&EntityKey>,
    path: &str,
) -> Result<(), ContractError> {
    if let Some(key) = resolved {
        match raw {
            Some(id) if id == key.network() => Ok(()),
            _ => Err(ContractError::conflict(
                path,
                "lifetime reference does not match network ID",
            )),
        }
    } else {
        Ok(())
    }
}

pub(crate) fn sweep_str(text: &str, path: &str) -> Result<(), ContractError> {
    if text.len() > MAX_STRING_BYTES {
        return Err(ContractError::limit(
            path,
            "string size in UTF-8 bytes",
            MAX_STRING_BYTES as u64,
        ));
    }
    Ok(())
}

pub(crate) fn sweep_opt_str(value: &Req<String>, path: &str) -> Result<(), ContractError> {
    if let Some(text) = value.0.as_ref() {
        sweep_str(text, path)?;
    }
    Ok(())
}

macro_rules! define_component_names {
    ($( $variant:ident : $key:literal );* $(;)?) => {
        /// Closed set of entity component names.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub(crate) enum ComponentName {
            $(
                #[doc = concat!("Component `", $key, "`.")]
                #[serde(rename = $key)]
                $variant,
            )*
        }

        impl ComponentName {
            /// Number of component names; the bit mask needs at most 64.
            pub(crate) const COUNT: usize = [$(stringify!($variant)),*].len();

            /// Bit for masks; index is the map order.
            #[must_use]
            pub(crate) const fn bit(self) -> u64 {
                1 << (self as u64)
            }
            /// JSON key of this component.
            #[must_use]
            pub(crate) const fn key(self) -> &'static str {
                match self {
                    $( Self::$variant => $key, )*
                }
            }
            /// Mask for a slice of names.
            #[must_use]
            pub(crate) fn mask_from_slice(names: &[Self]) -> u64 {
                let mut mask = 0_u64;
                for name in names {
                    mask |= name.bit();
                }
                mask
            }
        }
    };
}

macro_rules! define_component_map {
    ($( $field:ident : $variant:ident : $key:literal => $stored:ty );* $(;)?) => {
        /// Named entity component map; absent components mean not known.
        ///
        /// A key is absent or holds an object. A `null` value is rejected.
        #[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
        #[serde(deny_unknown_fields, rename_all = "camelCase")]
        pub(crate) struct ComponentMap {
            $(
                #[doc = concat!("Component `", $key, "`.")]
                #[serde(
                    default,
                    skip_serializing_if = "Option::is_none",
                    deserialize_with = "de_present"
                )]
                pub(crate) $field: Option<$stored>,
            )*
        }
    };
}

macro_rules! impl_map_core {
    ($( $field:ident : $variant:ident );* $(;)?) => {
        impl ComponentMap {
            /// Bit mask of present components.
            #[must_use]
            pub(crate) fn mask(&self) -> u64 {
                let mut mask = 0_u64;
                $( if self.$field.is_some() {
                    mask |= ComponentName::$variant.bit();
                } )*
                mask
            }
            /// True when the named component is present.
            #[must_use]
            pub(crate) fn has(&self, name: ComponentName) -> bool {
                $( if name == ComponentName::$variant {
                    return self.$field.is_some();
                } )*
                false
            }
            /// Clears the named component; network clear is a no-op.
            pub(crate) fn clear(&mut self, name: ComponentName) {
                if name == ComponentName::Network {
                    return;
                }
                $( if name == ComponentName::$variant {
                    self.$field = None;
                    return;
                } )*
            }
            /// True when no component is present.
            #[must_use]
            pub(crate) fn is_empty(&self) -> bool {
                $( self.$field.is_none() )&&*
            }
            /// Merges present set components into the target.
            pub(crate) fn merge_from(&mut self, set: &Self) {
                $( if set.$field.is_some() {
                    self.$field.clone_from(&set.$field);
                } )*
            }
            /// Moves every component that differs from `old` into `changed`.
            ///
            /// Returns true when at least one component moved.
            pub(crate) fn take_changes_from(&mut self, old: &Self, changed: &mut Self) -> bool {
                let mut any = false;
                $( if self.$field.is_some() && self.$field != old.$field {
                    changed.$field = self.$field.take();
                    any = true;
                } )*
                any
            }
        }
    };
}

// A component path is built only to report an error. A first call with an
// empty path finds the error; building the path for every component cost a
// large part of the time for the millions of movement patches in an export.
macro_rules! impl_map_check {
    ($( $field:ident : $variant:ident );* $(;)?) => {
        impl ComponentMap {
            /// Validates spawn or patch rules for present components. Errors
            /// name the component path below `path`.
            pub(crate) fn validate(
                &self,
                path: &str,
                context: ComponentContext,
            ) -> Result<(), ContractError> {
                if context == ComponentContext::Spawn && self.network.is_none() {
                    return Err(ContractError::missing(
                        path,
                        "spawn requires network component",
                    ));
                }
                $( if let Some(component) = self.$field.as_ref()
                    && component.validate("", context).is_err()
                {
                    let child = format!("{path}.{}", ComponentName::$variant.key());
                    component.validate(&child, context)?;
                } )*
                Ok(())
            }
            /// Checks string byte limits for present components.
            pub(crate) fn sweep(&self, path: &str) -> Result<(), ContractError> {
                $( if let Some(component) = self.$field.as_ref()
                    && component.sweep("").is_err()
                {
                    let child = format!("{path}.{}", ComponentName::$variant.key());
                    component.sweep(&child)?;
                } )*
                Ok(())
            }
            /// Lists resolved references to other entities.
            pub(crate) fn collect_references(&self, out: &mut Vec<EntityKey>) {
                $( if let Some(component) = self.$field.as_ref() {
                    component.references(out);
                } )*
            }
        }
    };
}

macro_rules! impl_map_links {
    ($( $field:ident : $variant:ident : $stored:ty );* $(;)?) => {
        impl ComponentMap {
            /// True when any link-carrying component is present.
            pub(crate) fn has_links(&self) -> bool {
                $( if self.$field.is_some() && <$stored as Component>::HAS_LINK {
                    return true;
                } )*
                false
            }
            /// Copies link-carrying components for follower refresh.
            pub(crate) fn follower_subset(&self) -> Self {
                let mut out = Self::default();
                $( if <$stored as Component>::HAS_LINK {
                    if let Some(value) = self.$field.as_ref() {
                        out.$field = Some(value.clone());
                    }
                } )*
                out
            }
            /// Visits each link with its component name.
            pub(crate) fn visit_links(
                &mut self,
                f: &mut impl FnMut(ComponentName, u64, &mut Req<EntityKey>, u64, bool),
            ) {
                $(
                    if let Some(component) = self.$field.as_mut() {
                        component.visit_links_mut(&mut |raw, resolved, slot, output| {
                            f(ComponentName::$variant, raw, resolved, slot, output);
                        });
                    }
                )*
            }
            /// Sets one follower link by token; true when changed.
            pub(crate) fn set_link_by_token(
                &mut self,
                component: ComponentName,
                slot: u64,
                output: bool,
                resolved: Option<EntityKey>,
            ) -> bool {
                $(
                    if component == ComponentName::$variant {
                        if let Some(target) = self.$field.as_mut() {
                            return target.set_link(slot, output, resolved);
                        }
                        return false;
                    }
                )*
                false
            }
            /// Copies one named component into another map.
            pub(crate) fn copy_one_to(&self, dest: &mut Self, name: ComponentName) {
                $(
                    if name == ComponentName::$variant {
                        dest.$field.clone_from(&self.$field);
                        return;
                    }
                )*
            }
        }
    };
}

macro_rules! component_list {
    ($callback:ident) => {
        $callback! {
            network: Network : "network" => NetworkComponent, NetworkComponent, whole;
            transform: Transform : "transform" => TransformComponent, PartialTransform, partial;
            parent: Parent : "parent" => ParentComponent, PartialParent, partial;
            flags: Flags : "flags" => FlagsComponent, PartialFlags, partial;
            skin: Skin : "skin" => SkinComponent, SkinComponent, whole;
            building: Building : "building" => BuildingComponent, BuildingComponent, whole;
            player: Player : "player" => Box<PlayerComponent>, Box<PlayerComponent>, whole;
            affiliation: Affiliation : "affiliation" => Box<AffiliationComponent>, Box<AffiliationComponent>, whole;
            combat: Combat : "combat" => CombatComponent, PartialCombat, partial;
            inventory: Inventory : "inventory" => Box<InventoryComponent>, Box<PartialInventory>, partial;
            metabolism: Metabolism : "metabolism" => Box<MetabolismComponent>, PartialMetabolism, partial;
            model_state: ModelState : "modelState" => ModelStateComponent, ModelStateComponent, whole;
            held_item: HeldItem : "heldItem" => HeldItemComponent, HeldItemComponent, whole;
            equipment: Equipment : "equipment" => Box<EquipmentComponent>, Box<EquipmentComponent>, whole;
            progression: Progression : "progression" => Box<ProgressionComponent>, Box<ProgressionComponent>, whole;
            misc: Misc : "misc" => MiscComponent, MiscComponent, whole;
            lock: Lock : "lock" => LockComponent, LockComponent, whole;
            io: Io : "io" => Box<IoComponent>, Box<IoComponent>, whole;
            resource: Resource : "resource" => ResourceComponent, ResourceComponent, whole;
            held_entity: HeldEntity : "heldEntity" => HeldEntityComponent, HeldEntityComponent, whole;
            base_projectile: BaseProjectile : "baseProjectile" => Box<BaseProjectileComponent>, Box<BaseProjectileComponent>, whole;
            dud_explosive: DudExplosive : "dudExplosive" => DudExplosiveComponent, DudExplosiveComponent, whole;
            base_vehicle: BaseVehicle : "baseVehicle" => Box<BaseVehicleComponent>, Box<BaseVehicleComponent>, whole;
            helicopter: Helicopter : "helicopter" => Box<HelicopterComponent>, Box<HelicopterComponent>, whole;
            motor_boat: MotorBoat : "motorBoat" => Box<MotorBoatComponent>, Box<MotorBoatComponent>, whole;
            hot_air_balloon: HotAirBalloon : "hotAirBalloon" => Box<HotAirBalloonComponent>, Box<HotAirBalloonComponent>, whole;
            sam_site: SamSite : "samSite" => Box<SamSiteComponent>, Box<SamSiteComponent>, whole;
            mini_copter: MiniCopter : "miniCopter" => Box<MiniCopterComponent>, Box<MiniCopterComponent>, whole;
            horse: Horse : "horse" => Box<HorseComponent>, Box<HorseComponent>, whole;
            modular_vehicle: ModularVehicle : "modularVehicle" => ModularVehicleComponent, ModularVehicleComponent, whole;
            modular_car: ModularCar : "modularCar" => Box<ModularCarComponent>, Box<ModularCarComponent>, whole;
            engine_storage: EngineStorage : "engineStorage" => Box<EngineStorageComponent>, Box<EngineStorageComponent>, whole;
            vehicle_module: VehicleModule : "vehicleModule" => VehicleModuleComponent, VehicleModuleComponent, whole;
            train_engine: TrainEngine : "trainEngine" => Box<TrainEngineComponent>, Box<TrainEngineComponent>, whole;
            base_train: BaseTrain : "baseTrain" => Box<BaseTrainComponent>, Box<BaseTrainComponent>, whole;
            submarine: Submarine : "submarine" => Box<SubmarineComponent>, Box<SubmarineComponent>, whole;
            snowmobile: Snowmobile : "snowmobile" => Box<SnowmobileComponent>, Box<SnowmobileComponent>, whole;
            attack_heli: AttackHeli : "attackHeli" => Box<AttackHeliComponent>, Box<AttackHeliComponent>, whole;
            attack_heli_turret: AttackHeliTurret : "attackHeliTurret" => Box<AttackHeliTurretComponent>, Box<AttackHeliTurretComponent>, whole;
            attack_heli_rockets: AttackHeliRockets : "attackHeliRockets" => Box<AttackHeliRocketsComponent>, Box<AttackHeliRocketsComponent>, whole;
            base_boat: BaseBoat : "baseBoat" => BaseBoatComponent, BaseBoatComponent, whole;
            diesel_engine: DieselEngine : "dieselEngine" => Box<DieselEngineComponent>, Box<DieselEngineComponent>, whole;
            bike: Bike : "bike" => Box<BikeComponent>, Box<BikeComponent>, whole;
            small_engine: SmallEngine : "smallEngine" => Box<SmallEngineComponent>, Box<SmallEngineComponent>, whole;
            player_boat: PlayerBoat : "playerBoat" => Box<PlayerBoatComponent>, Box<PlayerBoatComponent>, whole;
            steering_wheel: SteeringWheel : "steeringWheel" => Box<SteeringWheelComponent>, Box<SteeringWheelComponent>, whole;
            mounted_weapon: MountedWeapon : "mountedWeapon" => MountedWeaponComponent, MountedWeaponComponent, whole;
            cargo_plane: CargoPlane : "cargoPlane" => Box<CargoPlaneComponent>, Box<CargoPlaneComponent>, whole;
            mlrs: Mlrs : "mlrs" => Box<MlrsComponent>, Box<MlrsComponent>, whole;
            vehicle_lift: VehicleLift : "vehicleLift" => VehicleLiftComponent, VehicleLiftComponent, whole;
            catapult: Catapult : "catapult" => Box<CatapultComponent>, Box<CatapultComponent>, whole;
            ballista: Ballista : "ballista" => Box<BallistaComponent>, Box<BallistaComponent>, whole;
            ballista_gun: BallistaGun : "ballistaGun" => Box<BallistaGunComponent>, Box<BallistaGunComponent>, whole;
            battering_ram: BatteringRam : "batteringRam" => Box<BatteringRamComponent>, Box<BatteringRamComponent>, whole;
            sleeping_bag_camper: SleepingBagCamper : "sleepingBagCamper" => Box<SleepingBagCamperComponent>, Box<SleepingBagCamperComponent>, whole;
            camper_module: CamperModule : "camperModule" => Box<CamperModuleComponent>, Box<CamperModuleComponent>, whole;
            diver_propulsion_vehicle: DiverPropulsionVehicle : "diverPropulsionVehicle" => Box<DiverPropulsionVehicleComponent>, Box<DiverPropulsionVehicleComponent>, whole;
            gun_weapon_mod: GunWeaponMod : "gunWeaponMod" => GunWeaponModComponent, GunWeaponModComponent, whole;
            base_melee: BaseMelee : "baseMelee" => BaseMeleeComponent, BaseMeleeComponent, whole;
            timed_explosive: TimedExplosive : "timedExplosive" => Box<TimedExplosiveComponent>, Box<TimedExplosiveComponent>, whole;
            base_mountable: BaseMountable : "baseMountable" => Box<BaseMountableComponent>, Box<BaseMountableComponent>, whole;
        }
    };
}

pub(crate) use component_list;

macro_rules! define_schema {
    ($( $field:ident : $variant:ident : $key:literal => $stored:ty, $partial:ty, $kind:ident );* $(;)?) => {
        define_component_names! { $( $variant : $key );* }
        define_component_map! { $( $field : $variant : $key => $stored );* }
        impl_map_core! { $( $field : $variant );* }
        impl_map_check! { $( $field : $variant );* }
        impl_map_links! { $( $field : $variant : $stored );* }
    };
}

// Registry columns: Rust field, component name, JSON key, stored type, partial
// type, and replacement kind. `whole` replaces the component; `partial` has a
// dedicated partial type. The three boxed components are the largest by value,
// so boxing keeps `ComponentMap` small. `decode/partial.rs` generates the
// partial types from this one list.
component_list!(define_schema);

const _: () = assert!(ComponentName::COUNT <= u64::BITS as usize);
