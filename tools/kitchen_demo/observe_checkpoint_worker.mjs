/** Observe actual structured messages across the browser's BADAS worker boundary in Playwright. */
export async function observeCheckpointWorker(page, {sent, received}) {
  await page.exposeBinding('__kitchenWorkerObservation', (_source, direction, packet) => {
    if (direction === 'sent') sent?.(packet);
    else received?.(packet);
  });
  await page.addInitScript(({outgoing, incoming}) => {
    const workers = new WeakSet();
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (packet, ...rest) {
      if (packet?.type === 'init' && packet.manifest_sha256 && !workers.has(this)) {
        workers.add(this);
        if (incoming) this.addEventListener('message', event => {
          if (event.data?.type === 'crew_prediction') void window.__kitchenWorkerObservation('received', event.data);
        });
      }
      const result = Reflect.apply(post, this, [packet, ...rest]);
      if (outgoing && workers.has(this) && packet?.type === 'crew_fpv') {
        void window.__kitchenWorkerObservation('sent', packet);
      }
      return result;
    };
  }, {outgoing: !!sent, incoming: !!received});
}
