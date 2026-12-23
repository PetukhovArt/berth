import { nextTick } from 'vue';
import { isMotionEnabled, setMotionEnabled } from '../kit';

export { setMotionEnabled };

export async function withViewTransition(update: () => void | Promise<void>): Promise<void> {
  if (!isMotionEnabled() || document.hidden || typeof document.startViewTransition !== 'function') {
    await update();
    await nextTick();
    return;
  }
  let started = false;
  try {
    const transition = document.startViewTransition(async () => {
      started = true;
      await update();
      await nextTick();
    });
    transition.ready.catch(() => undefined);
    transition.finished.catch(() => undefined);
    await transition.updateCallbackDone;
  } catch (error) {
    if (started) throw error;
    await update();
    await nextTick();
  }
}
