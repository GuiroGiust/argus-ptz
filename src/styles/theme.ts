import { useEffect } from "react";

import { useUiStore } from "../stores/ui-store";

export function useThemeSync() {
  const theme = useUiStore((s) => s.theme);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);
}
