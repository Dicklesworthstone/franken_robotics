type Phase = 'loading' | 'inference';

// A download may hit four 120-second stalls before giving up. A transfer
// that keeps making progress can take longer. GPU operations have their own budget.
export const CHECKPOINT_IDLE_MS: Readonly<Record<Phase, number>> = {
  loading: 10 * 60_000,
  inference: 3 * 60_000,
};
const STAGES: Record<Phase, ReadonlySet<string>> = {
  loading: new Set(['manifest', 'adapter', 'runtime', 'cache-open', 'cache-check', 'download', 'cache-write', 'session-create']),
  inference: new Set(['batch-start', 'graph-read', 'session-create', 'run', 'readback', 'release', 'batch-end']),
};

/** Count visible time without real worker progress, independently of rendering. */
export class CheckpointWatchdog {
  private phase: Phase | null = null;
  private elapsedMs = 0;
  private lastMs = 0;
  private visible = true;
  private loadedBytes = 0;
  private batchActive = false;
  private camerasWaiting = false;

  private account(nowMs: number) {
    if (this.phase && this.visible) this.elapsedMs += Math.max(0, nowMs - this.lastMs);
    this.lastMs = nowMs;
  }

  start(nowMs: number, visible = true) {
    this.phase = 'loading';
    this.elapsedMs = 0;
    this.lastMs = nowMs;
    this.visible = visible;
    this.loadedBytes = 0;
    this.batchActive = false;
    this.camerasWaiting = false;
  }

  stop() {
    this.phase = null;
    this.elapsedMs = 0;
    this.batchActive = false;
    this.camerasWaiting = false;
  }

  ready(nowMs: number) {
    this.stop();
    this.lastMs = nowMs;
  }

  waiting(nowMs: number) {
    if (this.phase === 'loading') return;
    this.camerasWaiting = true;
    // Another camera joining the batch must not extend an already-armed timer.
    if (this.phase) return;
    this.phase = 'inference';
    this.elapsedMs = 0;
    this.lastMs = nowMs;
  }

  syncWaiting(waiting: boolean, nowMs: number) {
    this.camerasWaiting = waiting;
    if (waiting) this.waiting(nowMs);
    // Cancellation can remove every waiting camera while ORT still owns work.
    // Keep watching that work until its finally block reports batch-end.
    else if (this.phase === 'inference' && !this.batchActive) this.stop();
  }

  setVisible(visible: boolean, nowMs: number) {
    this.account(nowMs);
    this.visible = visible;
  }

  progress(packet: unknown, nowMs: number) {
    if (!packet || typeof packet !== 'object') return;
    const p = packet as Record<string, unknown>;
    if (p.type === 'loading') {
      if (this.phase !== 'loading' || typeof p.loaded_bytes !== 'number' ||
          !Number.isSafeInteger(p.loaded_bytes) || p.loaded_bytes <= this.loadedBytes) return;
      this.loadedBytes = p.loaded_bytes;
      this.elapsedMs = 0;
      this.lastMs = nowMs;
      return;
    }
    if (p.type !== 'checkpoint_progress' || (p.phase !== 'loading' && p.phase !== 'inference') ||
        typeof p.stage !== 'string' || !STAGES[p.phase].has(p.stage)) return;
    if (p.phase === 'inference' && p.stage === 'batch-start' && !this.phase) {
      this.phase = 'inference';
      this.elapsedMs = 0;
      this.lastMs = nowMs;
    }
    if (p.phase !== this.phase) return;
    if (p.stage === 'batch-start') this.batchActive = true;
    if (p.stage === 'batch-end') {
      this.batchActive = false;
      // Keep the inference timer armed when another camera is still queued or
      // awaiting its crew_prediction after an earlier or cancelled batch ends.
      if (!this.camerasWaiting) {
        this.stop();
        return;
      }
    }
    this.elapsedMs = 0;
    this.lastMs = nowMs;
  }

  check(nowMs: number): string | null {
    this.account(nowMs);
    const phase = this.phase;
    if (!phase || !this.visible || this.elapsedMs < CHECKPOINT_IDLE_MS[phase]) return null;
    this.stop();
    return `BADAS ${phase} stopped making progress for ${CHECKPOINT_IDLE_MS[phase] / 60_000} active minutes. Retry model loading to restart the on-device worker.`;
  }
}
