export const LIVE_HOLD_DURATION_MS = 1_500;

export type LiveHoldReleaseAction = "stop" | "cancel" | "none";

export function liveHoldHasElapsed(startedAtMs: number, nowMs: number): boolean {
  return Number.isFinite(startedAtMs)
    && Number.isFinite(nowMs)
    && nowMs - startedAtMs >= LIVE_HOLD_DURATION_MS;
}

export function liveHoldReleaseAction(
  wasRunningOnPointerDown: boolean,
  longPressTriggered: boolean,
): LiveHoldReleaseAction {
  if (wasRunningOnPointerDown) return "stop";
  return longPressTriggered ? "none" : "cancel";
}
