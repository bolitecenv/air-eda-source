import { findUnconnectedCopper } from './connectedCopper';

self.onmessage = (event: MessageEvent<Parameters<typeof findUnconnectedCopper>>) => {
  self.postMessage(findUnconnectedCopper(...event.data));
};
