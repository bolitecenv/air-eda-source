// Pointer devices can produce many samples between paints. Only coalesce
// presentation writes: tools and hit testing still receive every sample.
export function frameWriter<T>(write: (value: T) => void) {
  let frame: number | null = null;
  let latest: T;
  function flush() {
    frame = null;
    write(latest);
  }
  return {
    schedule(value: T) {
      latest = value;
      if (frame === null) frame = requestAnimationFrame(flush);
    },
    cancel() {
      if (frame !== null) cancelAnimationFrame(frame);
      frame = null;
    },
  };
}
