import { translate } from '../../common/messages';

/** User-facing failures shared by both browser compute engines. */
export class ComputeError extends Error {}

export function computeError(reason: 'unavailable' | 'timeout' | 'context' | 'version' = 'unavailable'): Error {
  const message = {
    unavailable: translate('ja', 'computeUnavailable'),
    timeout: translate('ja', 'computeTimeout'),
    context: translate('ja', 'computeContext'),
    version: translate('ja', 'computeVersion'),
  }[reason];
  return new ComputeError(message);
}
