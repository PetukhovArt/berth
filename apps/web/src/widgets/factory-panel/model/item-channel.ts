import { openChannelOn, useAction } from '../../../entities/session';

const opening = useAction();

export const itemChannelError = opening.error;

export const openItemChannel = ({ hub, key }: { hub: string; key: string }): Promise<boolean> => opening.run(() => openChannelOn(hub, key));
