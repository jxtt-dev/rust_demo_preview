import type * as React from 'react';
import { useLayoutEffect, useRef } from 'react';
import { useUiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import { DefaultOpenDetails, SliderNumberRow } from './ui.tsx';
import { CameraPositionEditor } from './CameraPositionEditor.tsx';
import { DEFAULT_CAMERA_FOV, DEFAULT_CAMERA_SPEED } from '../scene/camera.ts';

/** Camera box (bottom-right): the position editor, speed/FOV slider + number
 * pairs (bound by main), and a follow-mode chip in the panel header. */
export function CameraPanel(): React.JSX.Element {
  const ctx = useUi();
  const following = useUiState(s => s.following);
  const followName = useUiState(s => s.followName);
  const followWaiting = useUiState(s => s.followWaiting);

  const camPanel = useRef<HTMLDetailsElement>(null);
  const speed = useRef<HTMLInputElement>(null);
  const speedValue = useRef<HTMLInputElement>(null);
  const fov = useRef<HTMLInputElement>(null);
  const fovValue = useRef<HTMLInputElement>(null);

  // A layout effect completes the facade before main.tsx binds the controls.
  useLayoutEffect(() => { ctx.camPanelEl = camPanel.current; }, [ctx]);
  useLayoutEffect(() => { if (speed.current) ctx.cameraSpeed = speed.current; }, [ctx]);
  useLayoutEffect(() => { if (speedValue.current) ctx.cameraSpeedValue = speedValue.current; }, [ctx]);
  useLayoutEffect(() => { if (fov.current) ctx.cameraFov = fov.current; }, [ctx]);
  useLayoutEffect(() => { if (fovValue.current) ctx.cameraFovValue = fovValue.current; }, [ctx]);

  // The chip shows the name when it is known; a player with no live entity (a
  // despawn or pending respawn) switches it to the waiting state.
  const followChip = following ? (
    <>
      <span className="cam-follow-dot" aria-hidden="true">·</span>
      <span className="cam-follow-name" role="status">
        {followWaiting
          ? (followName ? `Waiting for Player: ${followName}` : 'Waiting for player')
          : (followName ? `Following Player: ${followName}` : 'Following')}
      </span>
      <button
        type="button"
        className="btn cam-unfollow"
        title="Stop following player"
        aria-label="Stop following player"
        onClick={(event) => {
          event.preventDefault();
          event.stopPropagation();
          ctx.setFollowing(false);
        }}
      >
        ✕
      </button>
    </>
  ) : null;

  return (
    <DefaultOpenDetails className="panel" defaultOpen ref={camPanel}>
      <summary>
        Camera
        {followChip}
      </summary>
      <div className="panel-body">
        <CameraPositionEditor />
        <SliderNumberRow label="Speed" min={1} max={300} step={1} defaultValue={DEFAULT_CAMERA_SPEED} rangeRef={speed} numberRef={speedValue} rangeLabel="Camera speed" numberLabel="Camera speed value" />
        <SliderNumberRow label="FOV" min={30} max={120} step={1} defaultValue={DEFAULT_CAMERA_FOV} rangeRef={fov} numberRef={fovValue} rangeLabel="Camera field of view" numberLabel="Camera field of view value" />
      </div>
    </DefaultOpenDetails>
  );
}
