import type { ActivityEvent, Components, EntityState, ReplayEvent, SpawnComponents } from './types.ts';
import { type Check, bool, entityKey, float, id, integer, isFloat32, list, literal, nBool, nFloat, nI32, nI32NonNegative, nId, nKey, nText, nU32, nVec, nVec4, nullable, object, requireValue, safe, text, u32, u32Id } from './checks.ts';
import { MAX_DURATION_MS, MAX_INPUT_BYTES } from './limits.ts';

const item = object({ uid: nId, itemId: nI32, slot: nI32, amount: nI32, skinId: nId, shortname: nText, displayName: nText });
const container = nullable(object({ uid: nId, slots: nI32, items: list(item) }));
const ioSlot = object({ slot: safe, niceName: nText, rawType: nI32, connectedId: nId, connectedEntity: nKey, connectedToSlot: nI32, inUse: nBool, colour: nI32, thickness: nFloat, origin: nVec, points: list(nVec4) });
const mountPoint = object({ index: nI32NonNegative, mountableId: nId, mountableEntity: nKey });
const magazine = nullable(object({ capacity: nI32, contents: nI32, ammoType: nI32 }));
const statModifier = object({ type: nI32, source: nI32, value: nFloat, timeRemaining: nFloat, duration: nFloat });
const componentChecks: Record<keyof Components, Check> = {
  network: object({ prefabId: nU32, group: nU32 }),
  transform: object({ position: nVec, rotation: nVec, space: literal('world', 'parent-local', 'unverified'), positionSource: literal('player-tick', 'entity-position', 'base-entity', null), rotationSource: literal('entity-position', 'base-entity', null), segment: safe, discontinuity: bool }),
  parent: object({ networkId: nId, entity: nKey, bone: nU32 }),
  flags: object({ entity: nI32, player: nI32 }), skin: object({ id: id() }),
  building: object({ modelId: nId, grade: nI32, beingDemolished: nBool }),
  player: object({ steamId: nId, name: nText }), affiliation: object({ clanId: nullable(id(true)), teamId: nId }),
  combat: object({ state: nI32, health: nFloat, maxHealth: nFloat, maxHealthOverride: nFloat }),
  inventory: object({ main: container, belt: container, wear: container }),
  metabolism: object(Object.fromEntries(['health', 'calories', 'hydration', 'heartrate', 'temperature', 'poison', 'radiationLevel', 'wetness', 'dirtyness', 'oxygen', 'bleeding', 'radiationPoisoning', 'comfort', 'pendingHealth'].map(key => [key, nFloat]).concat([['changedMask', nU32]]))),
  modelState: object({ waterLevel: nFloat, lookDir: nVec, flags: nI32, poseType: nI32, velocity: nVec, ladderType: nI32 }),
  heldItem: object({ itemUid: nId }), equipment: object({ mountedId: nId, mountedEntity: nKey, underwear: nU32, respawnId: nText }),
  progression: object({ bagCount: nI32, shelterCount: nI32, bbsCount: nI32 }), misc: object({ mortarCooldown: nFloat }),
  lock: object({ hasCode: nBool, hasGuestCode: nBool, hasAuth: nBool, hasGuestAuth: nBool }),
  io: object({ inputs: list(ioSlot), outputs: list(ioSlot) }), resource: object({ stage: nI32, health: nFloat }),
  heldEntity: object({ itemUid: nId }),
  baseProjectile: object({ primaryMagazine: magazine }),
  dudExplosive: object({ fuseTimeLeft: nFloat }),
  baseVehicle: object({ mountPoints: list(mountPoint) }),
  helicopter: object({ tiltRot: nVec, leftGunRot: nVec, rightGunRot: nVec, spotlightDir: nVec, weakSpotHealths: list(float) }),
  motorBoat: object({ storageId: nId, storageEntity: nKey, fuelStorageId: nId, fuelStorageEntity: nKey }),
  hotAirBalloon: object({ inflationAmount: nFloat, velocity: nVec, sinceLastBlast: nFloat }),
  samSite: object({ aimDir: nVec }),
  miniCopter: object({ fuelStorageId: nId, fuelStorageEntity: nKey, fuelFraction: nFloat, pitch: nFloat, roll: nFloat, yaw: nFloat }),
  horse: object({ stamina: nFloat, maxStamina: nFloat, gait: nI32, equipmentSpeedMod: nFloat, breedIndex: nI32, towEntityId: nId, towEntity: nKey, equipmentContainer: container, storageContainer: container, numStorageSlots: nI32, playerLeadingId: nId, playerLeadingEntity: nKey, modifiers: list(statModifier) }),
  modularVehicle: object({ editable: nBool }),
  modularCar: object({ steerAngle: nFloat, driveWheelVel: nFloat, throttleInput: nFloat, brakeInput: nFloat, fuelStorageId: nId, fuelStorageEntity: nKey, fuelFraction: nFloat, hasLock: nBool, lockCode: nText, whitelistUsers: list(id()) }),
  engineStorage: object({ isUsable: nBool, accelerationBoost: nFloat, topSpeedBoost: nFloat, fuelEconomyBoost: nFloat }),
  vehicleModule: object({ socketIndex: nI32 }),
  trainEngine: object({ throttleSetting: nI32, fuelStorageId: nId, fuelStorageEntity: nKey }),
  baseTrain: object({ time: nFloat, frontBogieYRot: nFloat, rearBogieYRot: nFloat, frontCouplingId: nId, frontCouplingEntity: nKey, frontCouplingToFront: nBool, rearCouplingId: nId, rearCouplingEntity: nKey, rearCouplingToFront: nBool, lootTypeIndex: nI32, lootPercent: nFloat, itemStorageId: nId, itemStorageEntity: nKey }),
  submarine: object({ throttle: nFloat, upDown: nFloat, rudder: nFloat, fuelStorageId: nId, fuelStorageEntity: nKey, fuelAmount: nFloat, torpedoStorageId: nId, torpedoStorageEntity: nKey, oxygen: nFloat, itemStorageId: nId, itemStorageEntity: nKey }),
  snowmobile: object({ steerInput: nFloat, driveWheelVel: nFloat, throttleInput: nFloat, brakeInput: nFloat, storageId: nId, storageEntity: nKey, fuelStorageId: nId, fuelStorageEntity: nKey, fuelFraction: nFloat }),
  attackHeli: object({ turretId: nId, turretEntity: nKey, rocketsId: nId, rocketsEntity: nKey }),
  attackHeliTurret: object({ clipAmmo: nI32, totalAmmo: nI32, gunState: nI32, xRot: nFloat, yRot: nFloat, heldEntityId: nId, heldEntity: nKey }),
  attackHeliRockets: object({ totalAmmo: nI32, rocketsSinceReload: nI32, hasFlares: nBool, ammoItemId: nI32, preferredAmmoType: nI32 }),
  baseBoat: object({ shoreDriftTimerValue: nFloat }),
  dieselEngine: object({ fuelTime: nFloat, startedByPlayerId: nId }),
  bike: object({ steerInput: nFloat, driveWheelVel: nFloat, throttleInput: nFloat, brakeInput: nFloat, storageId: nId, storageEntity: nKey, fuelStorageId: nId, fuelStorageEntity: nKey, fuelFraction: nFloat, sidecarAngle: nFloat, time: nFloat }),
  smallEngine: object({ fuelStorageId: nId, fuelStorageEntity: nKey }),
  playerBoat: object({ size: nVec, hasLock: nBool, lockCode: nText, whitelistUsers: list(id()), lastEditLocalPos: nVec, lastEditLocalRot: nVec, timeSinceLastUsed: nFloat }),
  steeringWheel: object({ hasLock: nBool, lockCode: nText }),
  mountedWeapon: object({ ammoItemId: nI32, ammoStackSize: nI32 }),
  cargoPlane: object({ startPos: nVec, endPos: nVec, secondsToTake: nFloat, secondsTaken: nFloat, dropped: nBool, dropPosition: nVec }),
  mlrs: object({ targetPos: nVec, curHitPos: nVec, rocketStorageId: nId, rocketStorageEntity: nKey, dashboardStorageId: nId, dashboardStorageEntity: nKey, ammoCount: nU32 }),
  vehicleLift: object({ platformIsOccupied: nBool, editableOccupant: nBool, driveableOccupant: nBool, occupantLockState: nI32 }),
  catapult: object({ ammoStorageId: nId, ammoStorageEntity: nKey, reloadProgress: nFloat, ammoType: nI32 }),
  ballista: object({ gunId: nId, gunEntity: nKey }),
  ballistaGun: object({ magazine, reloadProgress: nFloat, aimDir: nVec }),
  batteringRam: object({ fuelStorageId: nId, fuelStorageEntity: nKey, headId: nId, headEntity: nKey, steerInput: nFloat, driveWheelVel: nFloat, throttleInput: nFloat, brakeInput: nFloat, fuelFraction: nFloat, doorAngle: nFloat, time: nFloat }),
  sleepingBagCamper: object({ seatId: nId, seatEntity: nKey }),
  camperModule: object({ bbqId: nId, bbqEntity: nKey, lockerId: nId, lockerEntity: nKey, storageId: nId, storageEntity: nKey }),
  diverPropulsionVehicle: object({ fuelStorageId: nId, fuelStorageEntity: nKey, fuelAmount: nI32, fuelTicks: nI32 }),
  gunWeaponMod: object({ zoomLevel: nI32 }),
  baseMelee: object({ canThrowAsProjectile: nBool, onlyThrowAsProjectile: nBool }),
  timedExplosive: object({ parentId: nId, parentEntity: nKey, position: nVec, normal: nVec, rfOn: nBool, rfFrequency: nI32, creatorId: nId }),
  baseMountable: object({ mountedId: nId, mountedEntity: nKey }),
};

function reference(raw: string | null, key: string | null) {
  requireValue(key === null || (raw !== null && key.split(':')[0] === raw), 'Lifetime reference differs from raw ID');
}

/** Raw-ID/resolved-key pairs whose resolved keys must point at the raw network
 * ID. Vehicle storage, couplings, seats, and mounted weapons all resolve this
 * way, and their lifetimes are checked against the applied state exactly like
 * parent/equipment/io references. The key type keeps a misspelled component
 * name a compile error. */
const REFERENCE_PAIRS: Partial<Record<keyof Components, readonly (readonly [string, string])[]>> = {
  motorBoat: [['storageId', 'storageEntity'], ['fuelStorageId', 'fuelStorageEntity']],
  miniCopter: [['fuelStorageId', 'fuelStorageEntity']],
  horse: [['towEntityId', 'towEntity'], ['playerLeadingId', 'playerLeadingEntity']],
  modularCar: [['fuelStorageId', 'fuelStorageEntity']],
  trainEngine: [['fuelStorageId', 'fuelStorageEntity']],
  baseTrain: [['frontCouplingId', 'frontCouplingEntity'], ['rearCouplingId', 'rearCouplingEntity'], ['itemStorageId', 'itemStorageEntity']],
  submarine: [['fuelStorageId', 'fuelStorageEntity'], ['torpedoStorageId', 'torpedoStorageEntity'], ['itemStorageId', 'itemStorageEntity']],
  snowmobile: [['storageId', 'storageEntity'], ['fuelStorageId', 'fuelStorageEntity']],
  attackHeli: [['turretId', 'turretEntity'], ['rocketsId', 'rocketsEntity']],
  attackHeliTurret: [['heldEntityId', 'heldEntity']],
  bike: [['storageId', 'storageEntity'], ['fuelStorageId', 'fuelStorageEntity']],
  smallEngine: [['fuelStorageId', 'fuelStorageEntity']],
  mlrs: [['rocketStorageId', 'rocketStorageEntity'], ['dashboardStorageId', 'dashboardStorageEntity']],
  catapult: [['ammoStorageId', 'ammoStorageEntity']],
  ballista: [['gunId', 'gunEntity']],
  batteringRam: [['fuelStorageId', 'fuelStorageEntity'], ['headId', 'headEntity']],
  sleepingBagCamper: [['seatId', 'seatEntity']],
  camperModule: [['bbqId', 'bbqEntity'], ['lockerId', 'lockerEntity'], ['storageId', 'storageEntity']],
  diverPropulsionVehicle: [['fuelStorageId', 'fuelStorageEntity']],
  timedExplosive: [['parentId', 'parentEntity']],
  baseMountable: [['mountedId', 'mountedEntity']],
};
/** Every resolved-key/value pair a component set carries: the classic
 * parent/equipment/io references plus vehicle mount points and the reference
 * pairs above. */
export function referenceEntries(components: Components): string[] {
  const keys: string[] = [];
  if (components.parent?.entity) keys.push(components.parent.entity);
  if (components.equipment?.mountedEntity) keys.push(components.equipment.mountedEntity);
  if (components.io) {
    for (const slot of components.io.inputs) if (slot.connectedEntity) keys.push(slot.connectedEntity);
    for (const slot of components.io.outputs) if (slot.connectedEntity) keys.push(slot.connectedEntity);
  }
  if (components.baseVehicle) {
    for (const mount of components.baseVehicle.mountPoints) if (mount.mountableEntity) keys.push(mount.mountableEntity);
  }
  for (const name of Object.keys(components) as (keyof Components)[]) {
    if (!Object.hasOwn(REFERENCE_PAIRS, name)) continue;
    const pairs = REFERENCE_PAIRS[name];
    if (!pairs) continue;
    const component = components[name] as Record<string, unknown> | undefined;
    if (!component) continue;
    for (const [, entity] of pairs) {
      const key = component[entity];
      if (typeof key === 'string' && key !== '0') keys.push(key);
    }
  }
  return keys;
}
export function validateComponents(value: unknown, spawn: boolean): asserts value is SpawnComponents {
  requireValue(value !== null && typeof value === 'object' && !Array.isArray(value), 'Expected object');
  const c = value as Components;
  const keys = Object.keys(c) as (keyof Components)[];
  for (const name of keys) {
    requireValue(Object.hasOwn(componentChecks, name), 'Unknown object field');
    const check = componentChecks[name];
    check(c[name]);
    if (!Object.hasOwn(REFERENCE_PAIRS, name)) continue;
    const pairs = REFERENCE_PAIRS[name];
    if (pairs) {
      const component = c[name] as Record<string, unknown>;
      for (const [raw, entity] of pairs) reference(component[raw] as string | null, component[entity] as string | null);
    }
  }
  requireValue(!spawn || c.network !== undefined, 'Spawn requires network');
  if (c.transform) {
    const t = c.transform;
    requireValue((t.position === null) === (t.positionSource === null) && (t.rotation === null) === (t.rotationSource === null), 'Transform source/value mismatch');
  }
  if (c.parent) reference(c.parent.networkId, c.parent.entity);
  if (c.equipment) reference(c.equipment.mountedId, c.equipment.mountedEntity);
  if (c.baseVehicle) {
    const seats = new Set<number>();
    for (const mount of c.baseVehicle.mountPoints) {
      reference(mount.mountableId, mount.mountableEntity);
      if (mount.index === null) {
        requireValue(mount.mountableEntity === null, 'resolved mount requires a seat index');
      } else {
        requireValue(!seats.has(mount.index), 'duplicate mount index');
        seats.add(mount.index);
      }
    }
  }
  if (c.inventory) {
    const uids = new Set<string>();
    for (const box of Object.values(c.inventory)) if (box) {
      const slots = new Set<number>();
      for (const item of box.items) {
        if (item.uid !== null) { requireValue(!uids.has(item.uid), 'Duplicate item UID'); uids.add(item.uid); }
        if (item.slot !== null) { requireValue(!slots.has(item.slot), 'Duplicate inventory slot'); slots.add(item.slot); }
      }
    }
  }
  if (c.io) for (const direction of [c.io.inputs, c.io.outputs]) {
    let previous = -1;
    for (const slot of direction) { requireValue(slot.slot > previous, 'IO slots are not sorted and unique'); previous = slot.slot; reference(slot.connectedId, slot.connectedEntity); }
  }
}
const identity = object({ steamId: nId, name: nText });
const SOURCE_CHECK = object({ record: safe, offset: integer(0, MAX_INPUT_BYTES), rawType: integer(0, 255), subEvent: safe });
const PATCH_CLEAR_CHECK = list(literal(...Object.keys(componentChecks)));
const CONVAR_VALUE_CHECK = object({ name: text, value: text });
const STAT_VALUE_CHECK = object({ type: literal('none', 'number', 'text', 'i64', 'u64'), value: nullable(text) });
const spawnComponents: Check = c => validateComponents(c, true);
const patchComponents: Check = c => validateComponents(c, false);
const SPAWN_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('entity.spawn'), source: SOURCE_CHECK, entity: entityKey, components: spawnComponents }, ['source']);
const PATCH_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('entity.patch'), source: SOURCE_CHECK, entity: entityKey, set: patchComponents, clear: PATCH_CLEAR_CHECK }, ['source']);
const REMOVE_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('entity.remove'), source: SOURCE_CHECK, entity: entityKey, rawMode: integer(0, 255), reason: literal('unknown') }, ['source']);
const CHAT_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('chat.message'), source: SOURCE_CHECK, channel: nI32, sender: identity, text }, ['source']);
const STAT_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('stat.event'), source: SOURCE_CHECK, name: text, subject: identity, value: STAT_VALUE_CHECK }, ['source']);
const CONVAR_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('convar.event'), source: SOURCE_CHECK, values: list(CONVAR_VALUE_CHECK) }, ['source']);
const FLAGS_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('flags.event'), source: SOURCE_CHECK, targetId: id(), flags: u32 }, ['source']);
const FLOAT_SYNC_VALUE_CHECK = object({ type: literal('float'), value: float });
const RAW_SYNC_VALUE_CHECK = object({ type: literal('raw'), value: u32 });
const SYNC_VALUE_CHECK: Check = value => {
  const type = (value as { type?: unknown } | null)?.type;
  if (type === 'raw') RAW_SYNC_VALUE_CHECK(value);
  else FLOAT_SYNC_VALUE_CHECK(value);
};
const SYNC_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('sync.event'), source: SOURCE_CHECK, targetId: id(), syncKind: u32, value: SYNC_VALUE_CHECK, secondaryId: nId }, ['source']);
const GROUP_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('group.event'), source: SOURCE_CHECK, targetId: id(), token: u32 }, ['source']);
const TOKEN_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('token.event'), source: SOURCE_CHECK, token: u32 }, ['source']);
const VOICE_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('voice.event'), source: SOURCE_CHECK, speakerId: u32Id, bytes: u32, file: nText, offset: nU32 }, ['source']);
const FX_EVENT_CHECK = object({ tMs: safe, seq: safe, kind: literal('fx.event'), source: SOURCE_CHECK, pooledStringId: u32, pooledStringName: nText, effectType: nU32, number: nU32, targetId: nId, origin: nVec, normal: nVec, scale: nFloat, bone: nU32, sourceSteamId: nId, distanceOverride: nFloat, sourceEntityId: nId }, ['source']);
const ENTITY_STATE_CHECK = object({ entity: entityKey, components: spawnComponents });
const activityCheck = (duration: number): Check => object({ tMs: integer(0, duration), seq: safe, kind: literal('died', 'disconnected', 'left'), steamId: nId, name: nText, clanId: nullable(id(true)) });
export function validateEvent(value: unknown, duration: number): asserts value is ReplayEvent {
  requireValue(Number.isSafeInteger(duration) && duration >= 0 && duration <= MAX_DURATION_MS, 'Invalid duration');
  const v = value as ReplayEvent;
  requireValue(v && typeof v === 'object', 'Invalid event');
  integer(0, duration)(v.tMs);
  switch (v.kind) {
    case 'entity.spawn': SPAWN_EVENT_CHECK(v); break;
    case 'entity.patch':
      PATCH_EVENT_CHECK(v);
      requireValue(v.clear.length + Object.keys(v.set).length > 0 && new Set(v.clear).size === v.clear.length && !v.clear.includes('network') && v.clear.every(key => !Object.hasOwn(v.set, key)), 'Invalid patch clear/set'); break;
    case 'entity.remove': REMOVE_EVENT_CHECK(v); break;
    case 'chat.message': CHAT_EVENT_CHECK(v); break;
    case 'stat.event':
      STAT_EVENT_CHECK(v);
      if (v.value.type === 'none') requireValue(v.value.value === null, 'Invalid empty stat');
      else {
        text(v.value.value);
        if (v.value.type === 'u64' || v.value.type === 'i64') id(v.value.type === 'i64')(v.value.value);
        if (v.value.type === 'number') requireValue(/^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$/.test(v.value.value) && isFloat32(Number(v.value.value)), 'Invalid stat number');
      } break;
    case 'convar.event':
      CONVAR_EVENT_CHECK(v); break;
    case 'flags.event':
      FLAGS_EVENT_CHECK(v); break;
    case 'sync.event':
      SYNC_EVENT_CHECK(v); break;
    case 'group.event':
      GROUP_EVENT_CHECK(v); break;
    case 'token.event':
      TOKEN_EVENT_CHECK(v); break;
    case 'voice.event':
      VOICE_EVENT_CHECK(v); break;
    case 'fx.event':
      FX_EVENT_CHECK(v); break;
    default: throw new Error('Unknown event kind');
  }
}
export function validateEntity(value: unknown): asserts value is EntityState {
  ENTITY_STATE_CHECK(value);
}

export function validateActivity(value: unknown, duration: number): asserts value is ActivityEvent {
  requireValue(Number.isSafeInteger(duration) && duration >= 0 && duration <= MAX_DURATION_MS, 'Invalid duration');
  activityCheck(duration)(value);
}
