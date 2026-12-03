//! Partial component state for in-progress entity observations.
//!
//! Presence policy: a field the packet did not carry is `None` (or `Supplied::Absent`).
//! Decoders never substitute zero, `null`, or a zero vector for it. An entity packet
//! is a full snapshot: a component it omits is cleared, and an omitted field inside
//! a present component is `null`/default. Movement samples are deltas; their partial
//! transforms merge with the known transform.
use super::fields::Supplied;
use crate::contract::component_list;
use crate::contract::{
    AffiliationComponent, AttackHeliComponent, AttackHeliRocketsComponent,
    AttackHeliTurretComponent, BallistaComponent, BallistaGunComponent, BaseBoatComponent,
    BaseMeleeComponent, BaseMountableComponent, BaseProjectileComponent, BaseTrainComponent,
    BaseVehicleComponent, BatteringRamComponent, BikeComponent, BuildingComponent,
    CamperModuleComponent, CargoPlaneComponent, CatapultComponent, ComponentMap, ComponentName,
    Container, DieselEngineComponent, DiverPropulsionVehicleComponent, DudExplosiveComponent,
    EngineStorageComponent, EquipmentComponent, F32, GunWeaponModComponent, HeldEntityComponent,
    HeldItemComponent, HelicopterComponent, HorseComponent, HotAirBalloonComponent, IoComponent,
    LockComponent, MiniCopterComponent, MiscComponent, MlrsComponent, ModelStateComponent,
    ModularCarComponent, ModularVehicleComponent, MotorBoatComponent, MountedWeaponComponent,
    NetworkComponent, PlayerBoatComponent, PlayerComponent, PositionSource, ProgressionComponent,
    ResourceComponent, RotationSource, SamSiteComponent, SkinComponent, SleepingBagCamperComponent,
    SmallEngineComponent, SnowmobileComponent, SteeringWheelComponent, SubmarineComponent,
    TimedExplosiveComponent, TrainEngineComponent, TransformSpace, U64Str, VehicleLiftComponent,
    VehicleModuleComponent,
};

/// Partial transform: `None` fields were not supplied on the wire.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PartialTransform {
    /// Supplied position triple, in metres.
    pub(crate) position: Option<[Option<F32>; 3]>,
    /// Supplied rotation triple; the unit and order are unverified.
    pub(crate) rotation: Option<[Option<F32>; 3]>,
    /// Recorded position source.
    pub(crate) position_source: Option<PositionSource>,
    /// Recorded rotation source.
    pub(crate) rotation_source: Option<RotationSource>,
    /// Coordinate space.
    pub(crate) space: Option<TransformSpace>,
}

/// Partial parent link with explicit absent, null, and value states.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PartialParent {
    /// Raw parent network id.
    pub(crate) network_id: Supplied<U64Str>,
    /// Parent bone index.
    pub(crate) bone: Supplied<u32>,
}

/// Partial flag masks; the bit meanings are unverified.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PartialFlags {
    /// Entity flag mask.
    pub(crate) entity: Option<i32>,
    /// Player flag mask.
    pub(crate) player: Option<i32>,
}

/// Partial combat state.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PartialCombat {
    /// Combat state code; the values have no verified meaning.
    pub(crate) state: Option<i32>,
    /// Health. `Absent` when the packet omitted it; `Null` for the positive-infinity sentinel (unknown).
    pub(crate) health: Supplied<F32>,
    /// Maximum health.
    pub(crate) max_health: Option<F32>,
    /// Maximum health override.
    pub(crate) max_health_override: Option<F32>,
}

/// Partial metabolism values: only `Some` fields were supplied.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PartialMetabolism {
    pub(crate) health: Option<F32>,
    pub(crate) calories: Option<F32>,
    pub(crate) hydration: Option<F32>,
    pub(crate) heartrate: Option<F32>,
    pub(crate) temperature: Option<F32>,
    pub(crate) poison: Option<F32>,
    pub(crate) radiation_level: Option<F32>,
    pub(crate) wetness: Option<F32>,
    /// Dirtiness. The contract keeps the game spelling `dirtyness`.
    pub(crate) dirtyness: Option<F32>,
    pub(crate) oxygen: Option<F32>,
    pub(crate) bleeding: Option<F32>,
    pub(crate) radiation_poisoning: Option<F32>,
    pub(crate) comfort: Option<F32>,
    /// Health value that the game applies after the current tick.
    pub(crate) pending_health: Option<F32>,
    /// Changed-field mask; the domain rules are unverified.
    pub(crate) changed_mask: Option<u32>,
}

/// Partial three-container inventory. The inventory is a full snapshot: a
/// container that the snapshot omits is cleared, not kept. When all three
/// containers are absent, the whole inventory component is cleared.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PartialInventory {
    /// Main container snapshot.
    pub(crate) main: Option<Container>,
    /// Belt container snapshot.
    pub(crate) belt: Option<Container>,
    /// Wear container snapshot.
    pub(crate) wear: Option<Container>,
}

macro_rules! if_whole {
    (whole, $($t:tt)*) => {
        $($t)*
    };
    (partial, $($t:tt)*) => {};
}

macro_rules! define_partial_components {
    ($( $field:ident : $partial:ty );* $(;)?) => {
        /// Partial entity components: `None` means the component was not supplied.
        #[derive(Debug, Clone, PartialEq, Default)]
        pub(crate) struct PartialComponents {
            $( pub(crate) $field: Option<$partial>, )*
        }
    };
}

macro_rules! impl_partial_core {
    ($( $field:ident : $variant:ident );* $(;)?) => {
        impl PartialComponents {
            /// True when no partial component is present.
            pub(crate) fn is_empty(&self) -> bool {
                $( self.$field.is_none() )&&*
            }
            /// Names of components that this set does not carry.
            ///
            /// An entity packet is a full snapshot, so these are the components
            /// it clears (except the movement-owned transform; see
            /// `decode::entity::entity_clear_list`).
            pub(crate) fn absent_components(&self) -> Vec<ComponentName> {
                let mut absent = Vec::new();
                $( if self.$field.is_none() {
                    absent.push(ComponentName::$variant);
                } )*
                absent
            }
            /// Drops the buffered value of the named component.
            pub(crate) fn clear_component(&mut self, name: ComponentName) {
                $( if name == ComponentName::$variant {
                    self.$field = None;
                } )*
            }
        }
    };
}

macro_rules! impl_partial_whole {
    ($( $field:ident, $kind:ident );* $(;)?) => {
        impl PartialComponents {
            /// Moves every remaining whole partial into complete replacements.
            pub(crate) fn take_whole_into(&mut self, replacements: &mut ComponentMap) {
                $( if_whole!($kind,
                    if let Some(value) = self.$field.take() {
                        replacements.$field = Some(value);
                    }
                ); )*
            }
            /// Fills whole gaps from pending observations.
            pub(crate) fn merge_whole_from(&mut self, other: &Self) {
                $( if_whole!($kind,
                    if self.$field.is_none() {
                        self.$field.clone_from(&other.$field);
                    }
                ); )*
            }
        }
    };
}

macro_rules! define_partials {
    ($( $field:ident : $variant:ident : $key:literal => $stored:ty, $partial:ty, $kind:ident );* $(;)?) => {
        define_partial_components! { $( $field : $partial );* }
        impl_partial_core! { $( $field : $variant );* }
        impl_partial_whole! { $( $field, $kind );* }
    };
}

component_list!(define_partials);
