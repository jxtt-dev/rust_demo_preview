// React context that carries the imperative ReplayUI facade down the tree.

import { createContext, useContext } from 'react';
import type { ReplayUI } from './replayUi.ts';

export const UiContext = createContext<ReplayUI | null>(null);

export function useUi(): ReplayUI {
  const ui = useContext(UiContext);
  if (!ui) throw new Error('ReplayUI facade is not available');
  return ui;
}
