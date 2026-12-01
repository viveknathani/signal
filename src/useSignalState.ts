import { invoke } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect, useState } from "react";
import type { AppState } from "./types";

const APP_STATE_UPDATED_EVENT = "app://state-updated";

export function useSignalState() {
  const [appState, setAppState] = useState<AppState | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let disposed = false;
    let receivedUpdate = false;
    let unlisten: UnlistenFn | undefined;

    async function bootstrap() {
      try {
        unlisten = await getCurrentWebviewWindow().listen<AppState>(APP_STATE_UPDATED_EVENT, (event) => {
          if (!disposed) {
            receivedUpdate = true;
            setAppState(event.payload);
            setError(null);
          }
        });
        if (disposed) {
          unlisten();
          return;
        }

        const initialState = await invoke<AppState>("get_initial_state");
        if (!disposed && !receivedUpdate) {
          setAppState(initialState);
        }
      } catch (cause) {
        if (!disposed && !receivedUpdate) {
          setError(String(cause));
        }
      }
    }

    void bootstrap();
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  return { appState, error, loading: appState === null && error === null };
}
