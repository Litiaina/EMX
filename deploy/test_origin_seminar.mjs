// Explicitly opted-in test with a disposable PostgreSQL dataset and a local SFU.
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { fork } from 'node:child_process';
import { once } from 'node:events';
import { pathToFileURL } from 'node:url';
import { setTimeout as pause } from 'node:timers/promises';
import { observeMedia } from './test_origin_seminar_receiver.mjs';

assert.equal(process.env.MX_ORIGIN_SEMINAR_TEST_CONFIRM, 'isolated-loopback-media');
const { a, b, users } = JSON.parse(process.env.MX_ORIGIN_SEMINAR_FIXTURE);
assert.match(a, /^http:\/\/127\.0\.0\.1:\d+$/);
assert.match(b, /^http:\/\/127\.0\.0\.1:\d+$/);
const rtc = await import(pathToFileURL(process.env.MX_ORIGIN_RTC_NODE));
const seats = Number(process.env.MX_ORIGIN_SEMINAR_TEST_SEATS || 100);
assert.ok(Number.isInteger(seats) && seats >= 2 && seats <= 100);
const height = Number(process.env.MX_ORIGIN_SEMINAR_TEST_VIDEO_HEIGHT || 180);
assert.ok([180, 360, 720].includes(height));
const width = height * 16 / 9;
const holdSeconds = Number(process.env.MX_ORIGIN_SEMINAR_TEST_HOLD_SECONDS || 10);
assert.ok(Number.isInteger(holdSeconds) && holdSeconds >= 10 && holdSeconds <= 120);
const host = users[0];
const guests = users.slice(1, seats);
const rooms = [];
const sockets = [];
const frameReaders = [];
const receivers = [];
let audioSource, videoSource, audioTrack, videoTrack, audioTimer, videoTimer;

async function request(base, who, path, method = 'GET', body, expected = 200) {
  const response = await fetch(base + path, {
    method,
    headers: { Authorization: 'Bearer ' + who.token, ...(body ? {'Content-Type':'application/json'} : {}) },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(20_000),
  });
  assert.equal(response.status, expected, method + ' ' + path);
  const text = await response.text();
  return text ? JSON.parse(text) : null;
}

async function wait(check, label, limit = 20_000) {
  const deadline = Date.now() + limit;
  while (Date.now() < deadline) {
    if (await check()) return;
    await pause(50);
  }
  throw new Error('Timed out waiting for ' + label);
}

async function watch(base, person) {
  const ticket = await request(base, person, '/mx/v1/live/ticket', 'POST', undefined, 201);
  const socket = new WebSocket(base.replace('http:', 'ws:') + '/mx/v1/live?ticket=' + ticket.ticket);
  sockets.push(socket);
  let ready = false;
  socket.addEventListener('message', event => {
    if (JSON.parse(String(event.data)).type === 'live.ready') ready = true;
  });
  await wait(() => ready, 'workspace live ready');
}

async function launchReceivers(grants) {
  const child = fork(new URL('./test_origin_seminar_receiver.mjs', import.meta.url), [], {
    stdio: ['ignore', 'ignore', 'inherit', 'ipc'],
  });
  const state = { child, ready: 0, failure: '' };
  receivers.push(state);
  child.on('message', result => {
    if (result.failure) state.failure = result.failure;
    if (result.ready) state.ready = result.ready;
  });
  child.on('exit', () => state.failure ||= 'A receiver process exited');
  child.send(grants);
  return state;
}

try {
  const group = await request(a, host, '/mx/v1/collaboration/channels', 'POST', {
    kind: 'group', name: 'Synthetic seminar', description: '', member_uids: users.slice(1).map(user => user.uid),
  }, 201);
  const channel = group.channel?.uid || group.uid;
  assert.ok(channel);
  const path = '/mx/v1/collaboration/channels/' + channel;
  const call = path + '/call';
  assert.equal((await request(a, host, call)).can_start_seminar, true);
  assert.equal((await request(b, guests[0], call)).can_start_seminar, false);
  await request(b, guests[0], call, 'POST', { mode: 'seminar', session_uid: randomUUID() }, 403);

  const started = Date.now();
  await Promise.all([host, ...guests].map((person, i) => watch(i % 2 ? b : a, person)));
  const admit = async (base, person, presenter) => {
    const session = randomUUID();
    await request(base, person, call, 'POST', { mode: 'seminar', session_uid: session });
    const grant = await request(base, person, call + '/seminar-token', 'POST', { session_uid: session });
    assert.equal(grant.presenter, presenter);
    return { grant, url:base.replace('http:', 'ws:') + '/mx/v1/seminar' };
  };
  const join = async (base, person, presenter) => {
    const { grant, url } = await admit(base, person, presenter);
    const room = new rtc.Room();
    rooms.push(room);
    const received = observeMedia(room, rtc, frameReaders);
    await room.connect(url, grant.token, { autoSubscribe: true });
    return { room, received, grant };
  };
  const leader = await join(a, host, true);
  audioSource = new rtc.AudioSource(48000, 1);
  videoSource = new rtc.VideoSource(width, height);
  audioTrack = rtc.LocalAudioTrack.createAudioTrack('fixture microphone', audioSource);
  videoTrack = rtc.LocalVideoTrack.createVideoTrack('fixture camera', videoSource);
  const options = source => Object.assign(new rtc.TrackPublishOptions(), { source });
  await leader.room.localParticipant.publishTrack(audioTrack, options(rtc.TrackSource.SOURCE_MICROPHONE));
  await leader.room.localParticipant.publishTrack(videoTrack, options(rtc.TrackSource.SOURCE_CAMERA));
  let sample = 0;
  let producingAudio = false;
  audioTimer = setInterval(() => {
    if (producingAudio) return;
    producingAudio = true;
    const waveform = Int16Array.from({ length: 960 }, () => 1200 * Math.sin(sample++ * 2 * Math.PI * 440 / 48000));
    void audioSource.captureFrame(new rtc.AudioFrame(waveform, 48000, 1, 960))
      .catch(() => {}).finally(() => producingAudio = false);
  }, 20);
  const pixels = new Uint8Array(width * height * 4);
  let phase = 0;
  videoTimer = setInterval(() => {
    for (let i = 0; i < pixels.length; i += 4) {
      pixels[i] = (i / 4 + phase) % 256;
      pixels[i + 1] = 150;
      pixels[i + 2] = 80;
      pixels[i + 3] = 255;
    }
    phase++;
    videoSource.captureFrame(new rtc.VideoFrame(pixels, width, height, rtc.VideoBufferType.RGBA));
  }, 80);

  const observers = await Promise.all(guests.slice(0, 2).map((person, index) => join(index % 2 ? a : b, person, false)));
  // Separate receiver processes keep native SDK handle pressure independent of
  // the application's capacity. Each burst still contends for shared seats.
  for (let offset = 2; offset < guests.length; offset += 12) {
    const grants = await Promise.all(guests.slice(offset, offset + 12).map(async (person, index) => {
      const { grant, url } = await admit((offset + index) % 2 ? a : b, person, false);
      return { url, token: grant.token };
    }));
    const receiver = await launchReceivers(grants);
    await wait(() => {
      assert.equal(receiver.failure, '');
      return receiver.ready === grants.length;
    }, 'receiver process media', 45_000);
  }
  await wait(() => observers.every(({ received }) => received.audio && received.video),
    'a decoded audio and video frame at every seat', 30_000);
  if (seats < 100 && process.env.MX_ORIGIN_SEMINAR_BROWSER_CHECK) {
    const { checkBrowserAudience } = await import(pathToFileURL(process.env.MX_ORIGIN_SEMINAR_BROWSER_CHECK));
    await checkBrowserAudience(b, users[seats], channel);
    await wait(async () => (await request(b, host, call)).participants.length === seats, 'browser seat released');
  }
  assert.equal((await request(b, host, call)).participants.length, seats);
  if (seats === 100) {
    await request(a, users[100], call, 'POST', {mode:'seminar', session_uid:randomUUID()}, 409);
  }
  const viewer = observers[0];
  const forbiddenSource = new rtc.VideoSource(16, 16);
  const forbiddenTrack = rtc.LocalVideoTrack.createVideoTrack('rejected audience camera', forbiddenSource);
  try {
    await assert.rejects(viewer.room.localParticipant.publishTrack(forbiddenTrack, options(rtc.TrackSource.SOURCE_CAMERA)));
  } finally {
    await forbiddenTrack.close();
    await forbiddenSource.close();
  }
  await pause(holdSeconds * 1000);
  assert.ok(sockets.every(socket => socket.readyState === WebSocket.OPEN));
  assert.ok(rooms.every(room => room.connectionState === rtc.ConnectionState.CONN_CONNECTED));
  assert.ok(receivers.every(receiver => receiver.child.connected && !receiver.failure));
  assert.equal((await request(b, host, call)).participants.length, seats);
  let media_rejoined_through_other_router = false;
  if (observers.length > 1) {
    const retry = observers[1];
    const identity = retry.room.localParticipant.identity;
    await retry.room.disconnect();
    const resumed = new rtc.Room();
    rooms.push(resumed);
    const received = observeMedia(resumed, rtc, frameReaders);
    await resumed.connect(b.replace('http:', 'ws:') + '/mx/v1/seminar', retry.grant.token, { autoSubscribe: true });
    assert.equal(resumed.localParticipant.identity, identity);
    await wait(() => received.audio && received.video, 'media recovered across routers');
    media_rejoined_through_other_router = true;
    let replaced = false;
    resumed.on(rtc.RoomEvent.Disconnected, () => replaced = true);
    const replacement = await join(a, guests[1], false);
    assert.notEqual(replacement.room.localParticipant.identity, identity);
    await wait(() => replaced && replacement.received.audio && replacement.received.video,
      'replacement viewer received media and retired its earlier connection');
  }
  let removed = false;
  viewer.room.on(rtc.RoomEvent.Disconnected, () => removed = true);
  await request(b, host, path + '/members/' + guests[0].uid, 'DELETE', undefined, 204);
  for (const base of [a, b]) {
    const denied = await fetch(base + '/mx/v1/seminar/rtc/validate?access_token=' + encodeURIComponent(viewer.grant.token));
    assert.equal(denied.status, 403);
  }
  await wait(() => removed, 'active media removal', 15_000);
  console.log(JSON.stringify({
    seats, workspaces: sockets.length,
    audio_and_video_receivers: observers.length + receivers.reduce((count, receiver) => count + receiver.ready, 0),
    receiver_processes: receivers.length + 1,
    full_room_hold_seconds: holdSeconds,
    media_source: `synthetic ${width}x${height} video and mono audio`, application_routers: 2,
    receive_only_enforced: true, revoked_media_and_reconnect: true,
    media_rejoined_through_other_router,
    overflow_rejected: seats === 100, elapsed_ms: Date.now() - started,
  }));
} finally {
  clearInterval(videoTimer);
  clearInterval(audioTimer);
  for (const socket of sockets) socket.close();
  await Promise.allSettled(receivers.map(async ({ child }) => {
    if (!child.connected) return;
    const exited = once(child, 'exit');
    child.send('stop');
    await Promise.race([exited, pause(5000)]);
    if (child.exitCode === null && child.signalCode === null) child.kill();
  }));
  await Promise.allSettled(frameReaders.map(reader => reader.cancel()));
  await Promise.allSettled(rooms.map(room => room.disconnect()));
  await Promise.allSettled([audioTrack, videoTrack, audioSource, videoSource].map(track => track?.close()));
  await rtc.dispose();
}
