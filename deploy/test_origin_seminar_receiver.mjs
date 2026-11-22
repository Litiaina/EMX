import { pathToFileURL } from 'node:url';
import { setTimeout as pause } from 'node:timers/promises';

export function observeMedia(room, rtc, readers) {
  const received = { audio: false, video: false };
  room.on(rtc.RoomEvent.TrackSubscribed, track => {
    const isVideo = track.kind === rtc.TrackKind.KIND_VIDEO;
    const stream = isVideo ? new rtc.VideoStream(track) : new rtc.AudioStream(track);
    const reader = stream.getReader();
    readers.push(reader);
    void reader.read().then(({ value, done }) => {
      if (!done && value) received[isVideo ? 'video' : 'audio'] = true;
      return reader.cancel();
    }).catch(() => {});
  });
  return received;
}

if (process.send && process.env.MX_ORIGIN_SEMINAR_TEST_CONFIRM === 'isolated-loopback-media') {
  const rtc = await import(pathToFileURL(process.env.MX_ORIGIN_RTC_NODE));
  const rooms = [];
  const readers = [];
  let stopping = false;
  process.on('message', async message => {
    if (message === 'stop') {
      stopping = true;
      await Promise.allSettled(readers.map(reader => reader.cancel()));
      await Promise.allSettled(rooms.map(room => room.disconnect()));
      await rtc.dispose();
      process.disconnect();
      return;
    }
    try {
      const proofs = await Promise.all(message.map(async ({ url, token }) => {
        const room = new rtc.Room();
        rooms.push(room);
        const proof = observeMedia(room, rtc, readers);
        room.on(rtc.RoomEvent.Disconnected, () => {
          if (!stopping) process.send?.({ failure: 'A receiver disconnected' });
        });
        await room.connect(url, token, { autoSubscribe: true });
        return proof;
      }));
      const deadline = Date.now() + 30_000;
      while (Date.now() < deadline && !proofs.every(proof => proof.audio && proof.video)) await pause(100);
      if (!proofs.every(proof => proof.audio && proof.video)) throw new Error('A receiver did not decode audio and video');
      process.send?.({ ready: proofs.length });
    } catch (error) {
      process.send?.({ failure: error instanceof Error ? error.name + ': ' + error.message : 'Receiver error' });
    }
  });
}
