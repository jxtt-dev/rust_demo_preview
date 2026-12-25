// Version 1. Runtime input must be validated before these types are used.
// See docs/replay-format.md for the full replay format.
import type { SeekDelta } from './rowMirror.ts';
import type { LiveDemoRef } from './source.ts';
export type UInt64 = string;
export type Int64 = string;
export type UInt32 = string;
export type EntityKey = string;
export type Vec3 = [number, number, number];
export type Vec4 = [number, number, number, number];
/** Vector whose components may be absent; any null component makes it unknown. */
export type NullableVec3 = [number | null, number | null, number | null];
export type NullableVec4 = [number | null, number | null, number | null, number | null];

export interface Transform {
  position: NullableVec3 | null;
  rotation: NullableVec3 | null;
  space: "world" | "parent-local" | "unverified";
  positionSource: "player-tick" | "entity-position" | "base-entity" | null;
  rotationSource: "entity-position" | "base-entity" | null;
  segment: number;
  discontinuity: boolean;
}

export interface InventoryItem {
  uid: UInt64 | null;
  itemId: number | null; // signed int32, not an identifier string
  slot: number | null;
  amount: number | null;
  skinId: UInt64 | null;
  /** Incidental display metadata; null when unknown. */
  shortname: string | null;
  /** Incidental display metadata; null when unknown. */
  displayName: string | null;
}

export interface InventoryContainer {
  uid: UInt64 | null;
  slots: number | null;
  items: InventoryItem[];
}

/** Inventory container roles carried by one player. */
export type InventoryRole = keyof NonNullable<Components['inventory']>;

export interface IOSlot {
  slot: number;
  niceName: string | null;
  rawType: number | null;
  connectedId: UInt64 | null;
  connectedEntity: EntityKey | null;
  connectedToSlot: number | null;
  inUse: boolean | null;
  colour: number | null;
  thickness: number | null;
  origin: NullableVec3 | null;
  points: (NullableVec4 | null)[];
}

/** One vehicle mount point: a seat/attachment slot with a resolved lifetime. */
export interface MountPoint {
  index: number | null;
  mountableId: UInt64 | null;
  mountableEntity: EntityKey | null;
}

/** A weapon magazine snapshot (capacity/contents/ammo type), unverified semantics. */
export interface Magazine {
  capacity: number | null;
  contents: number | null;
  ammoType: number | null;
}

/** A stat modifier with a remaining duration; raw values, unverified semantics. */
export interface StatModifier {
  type: number | null;
  source: number | null;
  value: number | null;
  timeRemaining: number | null;
  duration: number | null;
}

export interface Components {
  network?: { prefabId: number | null; group: number | null };
  transform?: Transform;
  parent?: { networkId: UInt64 | null; entity: EntityKey | null; bone: number | null };
  flags?: { entity: number | null; player: number | null };
  skin?: { id: UInt64 };
  building?: { modelId: UInt64 | null; grade: number | null; beingDemolished: boolean | null };
  player?: { steamId: UInt64 | null; name: string | null };
  affiliation?: { clanId: Int64 | null; teamId: UInt64 | null };
  combat?: { state: number | null; health: number | null; maxHealth: number | null; maxHealthOverride: number | null };
  inventory?: { main: InventoryContainer | null; belt: InventoryContainer | null; wear: InventoryContainer | null };
  metabolism?: {
    health: number | null;
    calories: number | null;
    hydration: number | null;
    heartrate: number | null;
    temperature: number | null;
    poison: number | null;
    radiationLevel: number | null;
    wetness: number | null;
    dirtyness: number | null;
    oxygen: number | null;
    bleeding: number | null;
    radiationPoisoning: number | null;
    comfort: number | null;
    pendingHealth: number | null;
    changedMask: number | null;
  };
  modelState?: { waterLevel: number | null; lookDir: NullableVec3 | null; flags: number | null; poseType: number | null; velocity: NullableVec3 | null; ladderType: number | null };
  heldItem?: { itemUid: UInt64 | null };
  equipment?: { mountedId: UInt64 | null; mountedEntity: EntityKey | null; underwear: number | null; respawnId: string | null };
  progression?: { bagCount: number | null; shelterCount: number | null; bbsCount: number | null };
  misc?: { mortarCooldown: number | null };
  lock?: { hasCode: boolean | null; hasGuestCode: boolean | null; hasAuth: boolean | null; hasGuestAuth: boolean | null };
  io?: { inputs: IOSlot[]; outputs: IOSlot[] };
  resource?: { stage: number | null; health: number | null };
  heldEntity?: { itemUid: UInt64 | null };
  baseProjectile?: { primaryMagazine: Magazine | null };
  dudExplosive?: { fuseTimeLeft: number | null };
  baseVehicle?: { mountPoints: MountPoint[] };
  helicopter?: { tiltRot: NullableVec3 | null; leftGunRot: NullableVec3 | null; rightGunRot: NullableVec3 | null; spotlightDir: NullableVec3 | null; weakSpotHealths: number[] };
  motorBoat?: { storageId: UInt64 | null; storageEntity: EntityKey | null; fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null };
  hotAirBalloon?: { inflationAmount: number | null; velocity: NullableVec3 | null; sinceLastBlast: number | null };
  samSite?: { aimDir: NullableVec3 | null };
  miniCopter?: { fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null; fuelFraction: number | null; pitch: number | null; roll: number | null; yaw: number | null };
  horse?: {
    stamina: number | null; maxStamina: number | null; gait: number | null; equipmentSpeedMod: number | null; breedIndex: number | null;
    towEntityId: UInt64 | null; towEntity: EntityKey | null; equipmentContainer: InventoryContainer | null; storageContainer: InventoryContainer | null;
    numStorageSlots: number | null; playerLeadingId: UInt64 | null; playerLeadingEntity: EntityKey | null; modifiers: StatModifier[];
  };
  modularVehicle?: { editable: boolean | null };
  modularCar?: {
    steerAngle: number | null; driveWheelVel: number | null; throttleInput: number | null; brakeInput: number | null;
    fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null; fuelFraction: number | null; hasLock: boolean | null;
    lockCode: string | null; whitelistUsers: UInt64[];
  };
  engineStorage?: { isUsable: boolean | null; accelerationBoost: number | null; topSpeedBoost: number | null; fuelEconomyBoost: number | null };
  vehicleModule?: { socketIndex: number | null };
  trainEngine?: { throttleSetting: number | null; fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null };
  baseTrain?: {
    time: number | null; frontBogieYRot: number | null; rearBogieYRot: number | null;
    frontCouplingId: UInt64 | null; frontCouplingEntity: EntityKey | null; frontCouplingToFront: boolean | null;
    rearCouplingId: UInt64 | null; rearCouplingEntity: EntityKey | null; rearCouplingToFront: boolean | null;
    lootTypeIndex: number | null; lootPercent: number | null; itemStorageId: UInt64 | null; itemStorageEntity: EntityKey | null;
  };
  submarine?: {
    throttle: number | null; upDown: number | null; rudder: number | null;
    fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null; fuelAmount: number | null;
    torpedoStorageId: UInt64 | null; torpedoStorageEntity: EntityKey | null; oxygen: number | null;
    itemStorageId: UInt64 | null; itemStorageEntity: EntityKey | null;
  };
  snowmobile?: {
    steerInput: number | null; driveWheelVel: number | null; throttleInput: number | null; brakeInput: number | null;
    storageId: UInt64 | null; storageEntity: EntityKey | null; fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null; fuelFraction: number | null;
  };
  attackHeli?: { turretId: UInt64 | null; turretEntity: EntityKey | null; rocketsId: UInt64 | null; rocketsEntity: EntityKey | null };
  attackHeliTurret?: { clipAmmo: number | null; totalAmmo: number | null; gunState: number | null; xRot: number | null; yRot: number | null; heldEntityId: UInt64 | null; heldEntity: EntityKey | null };
  attackHeliRockets?: { totalAmmo: number | null; rocketsSinceReload: number | null; hasFlares: boolean | null; ammoItemId: number | null; preferredAmmoType: number | null };
  baseBoat?: { shoreDriftTimerValue: number | null };
  dieselEngine?: { fuelTime: number | null; startedByPlayerId: UInt64 | null };
  bike?: {
    steerInput: number | null; driveWheelVel: number | null; throttleInput: number | null; brakeInput: number | null;
    storageId: UInt64 | null; storageEntity: EntityKey | null; fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null;
    fuelFraction: number | null; sidecarAngle: number | null; time: number | null;
  };
  smallEngine?: { fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null };
  playerBoat?: { size: NullableVec3 | null; hasLock: boolean | null; lockCode: string | null; whitelistUsers: UInt64[]; lastEditLocalPos: NullableVec3 | null; lastEditLocalRot: NullableVec3 | null; timeSinceLastUsed: number | null };
  steeringWheel?: { hasLock: boolean | null; lockCode: string | null };
  mountedWeapon?: { ammoItemId: number | null; ammoStackSize: number | null };
  cargoPlane?: { startPos: NullableVec3 | null; endPos: NullableVec3 | null; secondsToTake: number | null; secondsTaken: number | null; dropped: boolean | null; dropPosition: NullableVec3 | null };
  mlrs?: { targetPos: NullableVec3 | null; curHitPos: NullableVec3 | null; rocketStorageId: UInt64 | null; rocketStorageEntity: EntityKey | null; dashboardStorageId: UInt64 | null; dashboardStorageEntity: EntityKey | null; ammoCount: number | null };
  vehicleLift?: { platformIsOccupied: boolean | null; editableOccupant: boolean | null; driveableOccupant: boolean | null; occupantLockState: number | null };
  catapult?: { ammoStorageId: UInt64 | null; ammoStorageEntity: EntityKey | null; reloadProgress: number | null; ammoType: number | null };
  ballista?: { gunId: UInt64 | null; gunEntity: EntityKey | null };
  ballistaGun?: { magazine: Magazine | null; reloadProgress: number | null; aimDir: NullableVec3 | null };
  batteringRam?: {
    fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null; headId: UInt64 | null; headEntity: EntityKey | null;
    steerInput: number | null; driveWheelVel: number | null; throttleInput: number | null; brakeInput: number | null;
    fuelFraction: number | null; doorAngle: number | null; time: number | null;
  };
  sleepingBagCamper?: { seatId: UInt64 | null; seatEntity: EntityKey | null };
  camperModule?: { bbqId: UInt64 | null; bbqEntity: EntityKey | null; lockerId: UInt64 | null; lockerEntity: EntityKey | null; storageId: UInt64 | null; storageEntity: EntityKey | null };
  diverPropulsionVehicle?: { fuelStorageId: UInt64 | null; fuelStorageEntity: EntityKey | null; fuelAmount: number | null; fuelTicks: number | null };
  gunWeaponMod?: { zoomLevel: number | null };
  baseMelee?: { canThrowAsProjectile: boolean | null; onlyThrowAsProjectile: boolean | null };
  timedExplosive?: { parentId: UInt64 | null; parentEntity: EntityKey | null; position: NullableVec3 | null; normal: NullableVec3 | null; rfOn: boolean | null; rfFrequency: number | null; creatorId: UInt64 | null };
  baseMountable?: { mountedId: UInt64 | null; mountedEntity: EntityKey | null };
}

export type ComponentName = keyof Components;
export type SpawnComponents = Components & { network: NonNullable<Components["network"]> };
export interface EntityState {
  entity: EntityKey;
  components: SpawnComponents;
}

export interface Source {
  record: number;
  offset: number;
  rawType: number;
  subEvent: number;
}

interface EventBase {
  tMs: number;
  seq: number;
  source?: Source;
}

export interface SpawnEvent extends EventBase {
  kind: "entity.spawn";
  entity: EntityKey;
  components: SpawnComponents;
}
export interface PatchEvent extends EventBase {
  kind: "entity.patch";
  entity: EntityKey;
  set: Components;
  clear: ComponentName[];
}
export interface RemoveEvent extends EventBase {
  kind: "entity.remove";
  entity: EntityKey;
  rawMode: number;
  reason: "unknown";
}
export interface ObservedIdentity {
  steamId: UInt64 | null;
  name: string | null;
}
export interface ChatEvent extends EventBase {
  kind: "chat.message";
  channel: number | null; // raw signed int32 channel; no inferred channel mapping
  sender: ObservedIdentity;
  text: string;
}
export type StatValue =
  | { type: "none"; value: null }
  | { type: "number" | "text" | "i64" | "u64"; value: string };
export interface StatEvent extends EventBase {
  kind: "stat.event";
  name: string;
  subject: ObservedIdentity;
  value: StatValue;
}
// Non-state events: validated on load, advance cursor only.
export interface FxEvent extends EventBase {
  kind: "fx.event";
  pooledStringId: number;
  pooledStringName: string | null;
  effectType: number | null;
  number: number | null;
  targetId: UInt64 | null;
  origin: NullableVec3 | null;
  normal: NullableVec3 | null;
  scale: number | null;
  bone: number | null;
  sourceSteamId: UInt64 | null;
  distanceOverride: number | null;
  sourceEntityId: UInt64 | null;
}
export interface ConvarEvent extends EventBase {
  kind: "convar.event";
  values: { name: string; value: string }[];
}
export interface FlagsEvent extends EventBase {
  kind: "flags.event";
  targetId: UInt64;
  flags: number;
}
/** Sync value: a float32 number, or a raw 32-bit word that is never read as float bits. */
export type SyncValue = { type: 'float'; value: number } | { type: 'raw'; value: number };

export interface SyncEvent extends EventBase {
  kind: "sync.event";
  targetId: UInt64;
  syncKind: number;
  value: SyncValue;
  secondaryId: UInt64 | null;
}
export interface GroupEvent extends EventBase {
  kind: "group.event";
  targetId: UInt64;
  token: number;
}
export interface TokenEvent extends EventBase {
  kind: "token.event";
  token: number;
}
export interface VoiceEvent extends EventBase {
  kind: "voice.event";
  speakerId: UInt32;
  bytes: number;
  file: string | null;
  offset: number | null;
}
export type ReplayEvent = SpawnEvent | PatchEvent | RemoveEvent | ChatEvent | StatEvent | FxEvent | ConvarEvent | FlagsEvent | SyncEvent | GroupEvent | TokenEvent | VoiceEvent;

/** One row of the `aux/activity` log, written by the exporter. The engine only
 * windows the rows; it does not derive them. */
export interface ActivityEvent {
  tMs: number;
  seq: number;
  kind: 'died' | 'disconnected' | 'left';
  steamId: UInt64 | null;
  name: string | null;
  /** Clan at the moment of the activity (the player's tracked clan, or null /
   * '0' when clanless). */
  clanId: Int64 | null;
}

/** Map surface of the applied state. `Map` and the reducer's copy-on-write
 * overlay both satisfy it. */
export interface RowMap<K, V> {
  get(key: K): V | undefined;
  has(key: K): boolean;
  set(key: K, value: V): void;
  delete(key: K): boolean;
  keys(): IterableIterator<K>;
  values(): IterableIterator<V>;
  [Symbol.iterator](): IterableIterator<[K, V]>;
}

/** Applied canonical scene at one cursor plus lifetime/sample indexes. */
export interface ReplayState {
  tMs: number;
  afterSeq: number;
  entities: RowMap<string, EntityState>;
  generations: RowMap<string, number>;
  sampleTimes: RowMap<string, number>;
  /** The sample before the current one, of the same movement. */
  previousSamples: RowMap<string, { tMs: number; transform: Transform }>;
  restored: boolean;
}

/** One movement between two recorded poses. The speeds, in metres per millisecond,
 * shape the curve between them; without them it is a straight line. */
export interface PoseEndpoint { entity: string; fromMs: number; toMs: number; from: Transform; to: Transform; fromVelocity?: Vec3; toVelocity?: Vec3 }
/** Full-cursor playback reply for an open, an explicit seek, or an advance whose
 * client cursor the worker did not hold. */
export interface Snapshot { tMs: number; afterSeq: number; entities: EntityState[]; chat: ChatEvent[]; endpoints: PoseEndpoint[]; activity: ActivityEvent[] }
/** Incremental reply: final rows for touched entities plus removed keys. */
export interface AdvanceDelta { tMs: number; afterSeq: number; changed: EntityState[]; removed: string[]; chat: ChatEvent[]; endpoints: PoseEndpoint[]; activity: ActivityEvent[] }

/** Worker-reported engine phase timings (timing mode). */
export interface EngineTiming { reduceMs: number; chatMs: number; endpointsMs: number; checkpointMs: number; activityMs: number }

export interface EntryIndex {
  path: string;
  bytes: number;
  records: number;
}
export interface TimelineEntryIndex extends EntryIndex {
  firstTMs: number;
  lastTMs: number;
  firstSeq: number;
  lastSeq: number;
}
export interface CheckpointIndex {
  tMs: number;
  afterSeq: number;
  entities: number;
  entries: EntryIndex[];
}

export interface PlayerObservation {
  tMs: number;
  seq: number;
  entity: EntityKey | null;
  name: string | null;
}
export interface PlayerCatalog {
  players: { steamId: UInt64; observations: PlayerObservation[] }[];
}

export interface TerrainMetadata {
  version: 1;
  width: number;
  height: number;
  origin: Vec3;
  stepX: Vec3;
  stepZ: Vec3;
  heightEncoding: "float32-le-metres";
  heightOrder: "row-z-column-x";
  surfaceWidth: number;
  surfaceHeight: number;
  surfaceOrder: "row-z-column-x";
}

/** One static map decor placement: native metres position, euler-degrees
 * rotation, and scale. The viewer applies the rotation in YXZ order; the map
 * format does not record an order, so the order is not verified. */
export interface DecorPlacement {
  prefabId: number;
  position: Vec3;
  rotation: Vec3;
  scale: Vec3;
}

export type CoverageGapKind =
  | 'healthSentinel' | 'parentLocalSpace' | 'metabolism' | 'tickParent'
  | 'positionWithParent' | 'ownershipMissing' | 'recorderBinding'
  | 'inventoryBinding' | 'inventoryConflict' | 'decodeFailure';

export interface Manifest {
  format: "rustreplay";
  version: 1;
  producer: {
    version: string;
    schemaRevision: string;
    prefabCatalogRevision: string | null;
    itemCatalogRevision: string | null;
  };
  inputBytes: number;
  durationMs: number;
  timing: { method: "recorded-packet-ms"; addedDelayMs: 0; gameDelay: "unverified" };
  coordinates: {
    space: "unity-native";
    units: "metres";
    axes: "x-right-y-up-z-forward";
    handedness: "left";
    rotationRepresentation: "native-xyz";
    rotationUnits: "unverified";
    rotationOrder: "unverified";
  };
  demo: { version: 3; recorderId: UInt64 | null; recordedAtRaw: string | null; recordedAtIso: string | null };
  map: { name: string | null; sizeMetres: number | null; seed: number | null; checksum: string | null };
  events: TimelineEntryIndex[];
  checkpoints: CheckpointIndex[];
  aux: { players: EntryIndex; chat: TimelineEntryIndex[]; stats: TimelineEntryIndex[]; activity: TimelineEntryIndex[] };
  terrain: { metadata: EntryIndex; heights: EntryIndex; surface: EntryIndex } | null;
  /** Static map decor placements. */
  decor: DecorPlacement[];
  requiredAssets: { prefabId: number; grade: number | null; skinId: UInt64 | null; modelId: UInt64 | null }[];
  coverage: {
    packets: { rawType: number; count: number; status: "supported" | "partial" | "unknown" }[];
    unknownPrefabIds: number[];
    unsupportedFields: string[];
    gaps: { kind: CoverageGapKind; fromMs: number; toMs: number; detail: string }[];
    warnings: string[];
  };
}

export interface TerrainData { metadata: TerrainMetadata; heights: Float32Array; surface: Uint8Array }

export interface ReplyTiming { engine: EngineTiming; archive: { coldDecodes: number; decodeMs: number } }

export type WorkerRequest =
  | { type: 'open'; file: Blob | LiveDemoRef; generation: number }
  | { type: 'seek'; tMs: number; generation: number }
  /** `afterSeq` is the cursor the client has applied. The worker falls back to a
   * full seek when its own cursor differs, so a cancelled or superseded request
   * can never make the two cursors diverge. */
  | { type: 'advance'; tMs: number; afterSeq: number; generation: number; speed?: number }
  | { type: 'chat-log'; file: Blob | LiveDemoRef; generation: number }
  | { type: 'activity-log'; file: Blob | LiveDemoRef; generation: number }
  | { type: 'timing'; enabled: boolean }
  /** Abort the active request and drop the queued one. Control message: it does
   * not change the generation gate. */
  | { type: 'cancel' }
  | { type: 'close' };

/** What a row says about the appearance of its entity: prefab, building grade and
 * skin. It selects the model. */
/** An object that stood in the world before the recording began, with the state
 * and the time at which the recording delivers it. */
export interface EarlyEntity extends EntityState {
  tMs: number;
  seq: number;
}
export type EntityLook = readonly [prefabId: number, grade: number | null, skinId: string];
export type WorkerReply =
  | { type: 'ready'; generation: number; manifest: Manifest; terrain: TerrainData | null; snapshot: Snapshot; players: PlayerCatalog; session?: string }
  /** Terrain of a live demo, which loads after its first frame. This reply and
   * `details` belong to the open demo, not to one request. */
  | { type: 'terrain'; terrain: TerrainData | null; decor: DecorPlacement[] }
  /** Manifest facts and players that a live demo learns while it decodes. */
  | { type: 'details'; manifest: Manifest; players: PlayerCatalog }
  /** Looks of decoded rows that the page may have to draw soon. */
  | { type: 'looks'; looks: EntityLook[] }
  | { type: 'early-bases'; rows: EarlyEntity[] }
  /** The first rows of the next `ready`, `snapshot`, or `advance` reply. The page
   * unpacks a large state in these parts, so it can draw in between. */
  | { type: 'rows'; rows: EntityState[] }
  /** State after a seek, as the change of the last state that the worker sent. */
  | { type: 'snapshot'; generation: number; delta: SeekDelta; timing?: ReplyTiming }
  | { type: 'advance'; generation: number; delta: AdvanceDelta; timing?: ReplyTiming }
  | { type: 'chat-log'; generation: number; text: string }
  | { type: 'chat-log-end'; generation: number }
  | { type: 'activity-log'; generation: number; text: string }
  | { type: 'activity-log-end'; generation: number }
  | { type: 'error'; generation: number; message: string }
  | { type: 'closed' };
