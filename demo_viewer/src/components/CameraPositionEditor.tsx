import type * as React from 'react';
import { useEffect, useLayoutEffect, useRef } from 'react';
import { flushSync } from 'react-dom';
import { update, useUiState } from '../state/store.ts';
import { useUi } from '../state/uiContext.ts';
import { formatVec3, parseCoordinate, setCameraReadoutText } from '../utils.ts';
import { CheckIcon } from './ui.tsx';

/** Camera position readout that opens an inline x/y/z editor. The readout is
 * rewritten imperatively at the render frame rate (see ReplayUI.showCamera), so
 * it is not part of the store. */
export function CameraPositionEditor(): React.JSX.Element {
  const ctx = useUi();
  const editingCam = useUiState(s => s.editingCam);

  const camReadout = useRef<HTMLButtonElement>(null);
  const camEdit = useRef<HTMLDivElement>(null);
  const camX = useRef<HTMLInputElement>(null);
  const camY = useRef<HTMLInputElement>(null);
  const camZ = useRef<HTMLInputElement>(null);

  useLayoutEffect(() => { ctx.camReadoutEl = camReadout.current; }, [ctx]);

  // Restore keyboard focus to the readout when the editor closes and focus was
  // dropped to the body (Enter/Escape hide the focused coordinate field). An
  // outside click keeps its own focus target.
  const wasEditing = useRef(false);
  useLayoutEffect(() => {
    if (wasEditing.current && !editingCam && document.activeElement === document.body) camReadout.current?.focus();
    wasEditing.current = editingCam;
  }, [editingCam]);

  const setReadoutText = (text: string): void => {
    setCameraReadoutText(camReadout.current, text);
  };

  const openCameraEdit = (): void => {
    flushSync(() => update(s => { s.editingCam = true; }));
    const pos = ctx.camPos;
    if (camX.current) camX.current.value = pos ? pos[0].toFixed(2) : '';
    if (camY.current) camY.current.value = pos ? pos[1].toFixed(2) : '';
    if (camZ.current) camZ.current.value = pos ? pos[2].toFixed(2) : '';
    camX.current?.focus();
    camX.current?.select();
  };

  // An empty or non-numeric field is not 0: it leaves the camera unchanged.
  const coordinate = (el: HTMLInputElement | null): number => parseCoordinate(el?.value ?? '');

  const commitCameraEdit = (): void => {
    const x = coordinate(camX.current);
    const y = coordinate(camY.current);
    const z = coordinate(camZ.current);
    update(s => { s.editingCam = false; });
    if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(z)) return;
    const position: [number, number, number] = [x, y, z];
    ctx.camPos = position;
    setReadoutText(formatVec3(position));
    ctx.onCameraPosition?.(position);
  };

  const cancelCameraEdit = (): void => {
    update(s => { s.editingCam = false; });
  };

  const onCoordinateKey = (event: React.KeyboardEvent<HTMLInputElement>): void => {
    if (event.key === 'Enter') { event.preventDefault(); commitCameraEdit(); }
    else if (event.key === 'Escape') cancelCameraEdit();
  };

  useEffect(() => {
    if (!editingCam) return;
    const onDown = (event: PointerEvent): void => {
      if (camEdit.current?.contains(event.target as Node)) return;
      cancelCameraEdit();
    };
    document.addEventListener('pointerdown', onDown);
    return () => document.removeEventListener('pointerdown', onDown);
  }, [editingCam]);

  return (
    <div className="cam-pos-row">
      <span className="cam-pos-label">POS</span>
      <button
        type="button"
        className="cam-readout-row"
        title="Click to edit position"
        hidden={editingCam}
        onClick={openCameraEdit}
        ref={camReadout}
      >
        <span className="visually-hidden">Camera position </span>
        <span className="cam-readout-text">x — · y — · z —</span>
      </button>
      <div className="cam-edit-row" hidden={!editingCam} ref={camEdit}>
        <label className="cam-field">x<input type="text" className="cam-coord" autoComplete="off" aria-label="Camera position x" ref={camX} onKeyDown={onCoordinateKey} /></label>
        <span className="cam-dot">·</span>
        <label className="cam-field">y<input type="text" className="cam-coord" autoComplete="off" aria-label="Camera position y" ref={camY} onKeyDown={onCoordinateKey} /></label>
        <span className="cam-dot">·</span>
        <label className="cam-field">z<input type="text" className="cam-coord" autoComplete="off" aria-label="Camera position z" ref={camZ} onKeyDown={onCoordinateKey} /></label>
        <button type="button" className="btn cam-confirm" aria-label="Apply camera position" onClick={commitCameraEdit}>
          <CheckIcon size={14} />
        </button>
      </div>
    </div>
  );
}
