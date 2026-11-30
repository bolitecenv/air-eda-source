/**
 * Runs at most one request at a time and retains only the newest queued input.
 *
 * Pointer-driven server previews should not debounce until the pointer stops,
 * nor should they flood the server with every mousemove. This queue sends the
 * first input immediately, then coalesces movement received while that request
 * is in flight into one trailing request.
 */
export class LatestRequestQueue<T> {
  private pending: T | undefined;
  private running = false;
  private generation = 0;

  constructor(
    private readonly run: (input: T, generation: number) => Promise<void>,
  ) {}

  submit(input: T) {
    this.pending = input;
    this.pump();
  }

  invalidate() {
    this.generation += 1;
    this.pending = undefined;
  }

  isCurrent(generation: number) {
    return generation === this.generation;
  }

  private pump() {
    if (this.running || this.pending === undefined) return;
    const input = this.pending;
    const generation = this.generation;
    this.pending = undefined;
    this.running = true;

    void this.run(input, generation)
      .catch(() => {
        // Request-specific UI/error handling belongs to the worker. A rejected
        // item must not stall the newest pointer intent behind it.
      })
      .finally(() => {
        this.running = false;
        this.pump();
      });
  }
}
