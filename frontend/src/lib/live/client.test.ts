import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MxLiveClient } from './client';
import { apiJson } from '../api/client';
vi.mock('../api/client', () => ({ apiJson: vi.fn(), hasAuthTokens: () => true }));

class Socket {
  static OPEN = 1;
  static instances: Socket[] = [];
  readyState = 0;
  closed = false;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(public url: string) { Socket.instances.push(this); }
  open() { this.readyState = 1; this.onopen?.(); }
  message(type = 'live.heartbeat', sequence?: number) {
    this.onmessage?.({ data: JSON.stringify({ type, sequence }) });
  }
  close() { this.closed = true; this.readyState = 3; }
}
let live: MxLiveClient;
const ticket = { ticket: 'ticket', heartbeat_ms: 5000, stale_after_ms: 15000 };
beforeEach(() => {
  vi.useFakeTimers(); vi.setSystemTime(100000);
  Socket.instances = [];
  vi.stubGlobal('WebSocket', Socket);
  vi.stubGlobal('window', Object.assign(new EventTarget(), { setTimeout, clearTimeout, setInterval, clearInterval }));
  vi.stubGlobal('document', new EventTarget());
  vi.stubGlobal('location', { protocol: 'https:', host: 'mx.example' });
  vi.mocked(apiJson).mockReset().mockResolvedValue(ticket);
  live = new MxLiveClient(() => undefined);
});
afterEach(() => { live.stop(); vi.useRealTimers(); vi.unstubAllGlobals(); });

describe('live connection recovery', () => {
  it('detects a half-open socket that never reports close', async () => {
    live.start(); await vi.advanceTimersByTimeAsync(0);
    const old = Socket.instances[0]; old.open(); old.message('live.ready');
    await vi.advanceTimersByTimeAsync(21000);
    expect(old.closed).toBe(true);
    expect(Socket.instances).toHaveLength(2);
  });
  it('keeps a healthy socket alive while heartbeat messages arrive', async () => {
    live.start(); await vi.advanceTimersByTimeAsync(0);
    const socket = Socket.instances[0]; socket.open(); socket.message('live.ready');
    for (let i = 0; i < 10; i++) { await vi.advanceTimersByTimeAsync(5000); socket.message(); }
    expect(socket.closed).toBe(false);
    expect(Socket.instances).toHaveLength(1);
  });
  it('retries a socket which never completes its handshake', async () => {
    live.start(); await vi.advanceTimersByTimeAsync(0);
    Socket.instances[0].open();
    await vi.advanceTimersByTimeAsync(11000);
    expect(Socket.instances[0].closed).toBe(true);
    expect(Socket.instances).toHaveLength(2);
  });
  it('does not install a stale ticket after stop and restart', async () => {
    let first!: (value: unknown) => void;
    vi.mocked(apiJson).mockImplementationOnce(() => new Promise((resolve) => first = resolve));
    live.start(); live.stop(); live.start();
    await vi.advanceTimersByTimeAsync(0);
    first(ticket); await vi.advanceTimersByTimeAsync(0);
    expect(Socket.instances).toHaveLength(1);
    live.stop(); await vi.advanceTimersByTimeAsync(120000);
    expect(Socket.instances).toHaveLength(1);
  });
  it('replays after the last delivered frame across reconnects', async () => {
    const received = vi.fn();
    const connection = vi.fn();
    live = new MxLiveClient(received, connection);
    live.start(); await vi.advanceTimersByTimeAsync(0);
    const first = Socket.instances[0]; first.open();
    expect(connection).not.toHaveBeenCalledWith(true);
    first.message('live.ready', 100);
    first.message('sync.required', 100);
    first.message('message.created', 101);
    first.message('message.created', 101);
    first.onclose?.();
    await vi.advanceTimersByTimeAsync(1000);
    const second = Socket.instances[1];
    expect(new URL(second.url).searchParams.get('after')).toBe('101');
    second.open(); second.message('live.ready', 150);
    second.message('message.created', 102);
    second.message('live.heartbeat', 104);
    second.onclose?.();
    await vi.advanceTimersByTimeAsync(1000);
    expect(new URL(Socket.instances[2].url).searchParams.get('after')).toBe('104');
    expect(received.mock.calls.map(([m]) => m.sequence)).toEqual([100, 101, 102]);
  });
  it('resets the replay cursor when a restored server requests a snapshot', async () => {
    live.start(); await vi.advanceTimersByTimeAsync(0);
    const first = Socket.instances[0];
    first.message('live.ready', 300);
    first.message('sync.required', 300);
    first.onclose?.(); await vi.advanceTimersByTimeAsync(1000);
    const second = Socket.instances[1]; second.message('live.ready', 10);
    second.message('sync.required', 10);
    second.onclose?.(); await vi.advanceTimersByTimeAsync(1000);
    expect(new URL(Socket.instances[2].url).searchParams.get('after')).toBe('10');
  });
  it('reconnects promptly when the browser reports network recovery', async () => {
    vi.mocked(apiJson).mockRejectedValueOnce(new TypeError('offline'));
    live.start(); await vi.advanceTimersByTimeAsync(0);
    window.dispatchEvent(new Event('online'));
    await vi.advanceTimersByTimeAsync(0);
    expect(Socket.instances).toHaveLength(1);
  });
});
