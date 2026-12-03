//! Vehicle components: seats, rotors, storage, engines, couplings, and rideable mounts.

mod air;
mod land;
mod mounts;
mod water;

pub(crate) use air::{
    AttackHeliComponent, AttackHeliRocketsComponent, AttackHeliTurretComponent,
    CargoPlaneComponent, HelicopterComponent, HotAirBalloonComponent, MiniCopterComponent,
};
pub(crate) use land::{
    BaseTrainComponent, BikeComponent, CamperModuleComponent, DieselEngineComponent,
    EngineStorageComponent, ModularCarComponent, ModularVehicleComponent,
    SleepingBagCamperComponent, SmallEngineComponent, SnowmobileComponent, SteeringWheelComponent,
    TrainEngineComponent, VehicleLiftComponent, VehicleModuleComponent,
};
pub(crate) use mounts::{BaseMountableComponent, BaseVehicleComponent, HorseComponent};
pub(crate) use water::{
    BaseBoatComponent, DiverPropulsionVehicleComponent, MotorBoatComponent, PlayerBoatComponent,
    SubmarineComponent,
};
