import * as React from 'react';
import { useCallback, useLayoutEffect, useRef } from 'react';

type DetailsProps = React.DetailsHTMLAttributes<HTMLDetailsElement> & {
  /** Initial open state, applied on mount. */
  defaultOpen?: boolean;
  /** When this value changes, `defaultOpen` is applied again (it only ever
   * opens, so a user collapse is not undone by an unrelated re-render). */
  openOn?: unknown;
  ref?: React.Ref<HTMLDetailsElement>;
};

/** Uncontrolled <details>: React never writes `open`, so the user's collapse
 * state is the single owner. `openOn` re-applies `defaultOpen` on demand. */
export function DefaultOpenDetails({ defaultOpen = false, openOn, children, ref: external, ...rest }: DetailsProps): React.JSX.Element {
  const inner = useRef<HTMLDetailsElement>(null);
  // The latest `defaultOpen` for the `openOn` trigger; it is not an effect
  // dependency, because the trigger, not the value, decides when to apply it.
  const openWhenTriggered = useRef(defaultOpen);
  // Update the ref in a layout effect, before the trigger effect below reads
  // it, so a discarded concurrent render cannot leave an uncommitted value.
  useLayoutEffect(() => { openWhenTriggered.current = defaultOpen; });
  useLayoutEffect(() => {
    if (openWhenTriggered.current && inner.current) inner.current.open = true;
    // Mount-only unless the caller supplies an `openOn` trigger.
  }, [openOn]);
  const setRefs = useCallback((el: HTMLDetailsElement | null): void => {
    inner.current = el;
    if (typeof external === 'function') external(el);
    else if (external) external.current = el;
  }, [external]);
  return (
    <details ref={setRefs} {...rest}>{children}</details>
  );
}

/** Collapsible panel/section wrapper: details + summary + body div in one. */
export function Panel({ title, variant = 'section', modifier, defaultOpen, children, ...rest }: {
  title: React.ReactNode;
  variant?: 'section' | 'sub' | 'panel';
  /** Extra details class (`panel-activity`). */
  modifier?: string;
  defaultOpen?: boolean;
  children: React.ReactNode;
} & Omit<React.DetailsHTMLAttributes<HTMLDetailsElement>, 'children' | 'className' | 'open'>): React.JSX.Element {
  const detailsClass = `${variant}${modifier ? ` ${modifier}` : ''}`;
  return (
    <DefaultOpenDetails className={detailsClass} defaultOpen={defaultOpen} {...rest}>
      <summary>{title}</summary>
      <div className={variant === 'panel' ? 'panel-body' : 'section-body'}>{children}</div>
    </DefaultOpenDetails>
  );
}

/** Checkbox row used for every view toggle. `disabled` dims the row and blocks
 * interaction (used for dependent disables in ViewSettings). The wrapping label
 * supplies the accessible name, matching the visible text. */
export function ToggleRow({ checked, label, disabled, onChange }: {
  checked: boolean;
  label: string;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}): React.JSX.Element {
  return (
    <label className={disabled ? 'check is-disabled' : 'check'} aria-disabled={disabled || undefined}>
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(event) => onChange(event.currentTarget.checked)} />
      {label}
    </label>
  );
}

/** Label + range slider + number input bound to the same value. The inputs
 * stay uncontrolled: callers sync them through refs (see ReplayUI.reset), so a
 * partially typed value is never overwritten by a render. */
export function SliderNumberRow({ label, min, max, step, defaultValue, disabled, rangeRef, numberRef, rangeLabel, numberLabel, variant = 'slider' }: {
  label: string;
  min: number | string;
  max: number | string;
  step: number | string;
  defaultValue: number | string;
  disabled?: boolean;
  rangeRef?: React.RefObject<HTMLInputElement | null>;
  numberRef?: React.RefObject<HTMLInputElement | null>;
  rangeLabel: string;
  numberLabel: string;
  variant?: 'slider' | 'distance';
}): React.JSX.Element {
  return (
    <div className={`${variant === 'slider' ? 'slider-row' : 'distance-row'}${disabled ? ' is-disabled' : ''}`} aria-disabled={disabled || undefined}>
      <span className={variant === 'slider' ? 'sl' : 'distance-name'}>{label}</span>
      <input type="range" min={min} max={max} step={step} defaultValue={defaultValue} disabled={disabled} aria-label={rangeLabel} ref={rangeRef} />
      <input type="number" min={min} max={max} step={step} defaultValue={defaultValue} disabled={disabled} aria-label={numberLabel} ref={numberRef} />
    </div>
  );
}

/** Label/value grid (`div.kv`). */
export function Kv({ children }: {
  children?: React.ReactNode;
}): React.JSX.Element {
  return <div className="kv">{children}</div>;
}

/** One `k`/`v` row inside a Kv. */
export function KvRow({ k, children }: {
  k: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return <><span className="k">{k}</span><span className="v">{children}</span></>;
}

/** Muted placeholder line (no results, no data). Pass className for row
 * variants (`chat-row muted`) or other placeholder styles. */
export function EmptyState({ className = 'muted', children }: {
  className?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return <p className={className}>{children}</p>;
}

export interface InventoryTipData {
  cx: number;
  cy: number;
  name: string;
  short: string;
  id: string;
}

/** Gap between the cursor and the tooltip, and the viewport margin, in pixels. */
const TIP_OFFSET = 14;
const TIP_MARGIN = 4;

export function InventoryTip({ tip }: { tip: InventoryTipData | null }): React.JSX.Element {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!tip || !el) return;
    el.hidden = false;
    const width = el.offsetWidth;
    const height = el.offsetHeight;
    let left = tip.cx + TIP_OFFSET;
    if (left + width > window.innerWidth - TIP_MARGIN) left = tip.cx - width - TIP_OFFSET;
    left = Math.max(TIP_MARGIN, left);
    let top = tip.cy + TIP_OFFSET;
    if (top + height > window.innerHeight - TIP_MARGIN) top = tip.cy - height - TIP_OFFSET;
    top = Math.max(TIP_MARGIN, top);
    el.style.left = `${left}px`;
    el.style.top = `${top}px`;
  }, [tip]);
  return (
    <div className="inv-tip" hidden={tip === null} ref={ref}>
      {tip ? (
        <>
          <div className="ti-name">{tip.name}</div>
          <div>{tip.short}</div>
          <div>{`ID: ${tip.id}`}</div>
        </>
      ) : null}
    </div>
  );
}

// Copy of the Lucide "copy" icon SVG (ISC License, Lucide Authors).
// https://lucide.dev/icons/copy
export function CopyIcon({ size = 12 }: { size?: number }): React.JSX.Element {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <rect width="14" height="14" x="8" y="8" rx="2" ry="2" />
      <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" />
    </svg>
  );
}

// Copy of the Lucide "check" icon SVG (ISC).
// https://lucide.dev/icons/check
export function CheckIcon({ size = 14 }: { size?: number }): React.JSX.Element {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M20 6 9 17l-5-5" />
    </svg>
  );
}
