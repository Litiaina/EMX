<script lang="ts">
  import { onMount } from 'svelte';
  import { Mic, MicOff, MonitorUp, PhoneOff, Video, VideoOff, Volume2, Minimize2, Maximize2 } from '@lucide/svelte';
  import type { Room, Track } from 'livekit-client';
  import { joinCall, leaveCall, seminarToken } from '../api/workspace';
  import { operationUid } from '../api/operation';
  import { callPermissionMessage } from '../call/controller';

  let { channelUid, channelName, onEnded }: {
    channelUid: string;
    channelName: string;
    onEnded: () => void;
  } = $props();

  const sessionUid = operationUid();
  let room: Room | undefined;
  let disposed = false;
  let joined = false;
  let presenter = $state(false);
  let status = $state<'joining' | 'connected' | 'reconnecting' | 'disconnected'>('joining');
  let failure = $state('');
  let participantCount = $state(0);
  let roomLimit = $state(100);
  let microphone = $state(false);
  let camera = $state(false);
  let sharing = $state(false);
  let minimized = $state(false);
  let enableAudio = $state(false);
  let mediaBusy = $state(false);
  let videoTrack = $state.raw<Track | undefined>();
  let audioTracks = $state.raw<Track[]>([]);

  onMount(() => {
    void connect();
    const close = () => { finish(); onEnded(); };
    window.addEventListener('pagehide', close);
    return () => {
      window.removeEventListener('pagehide', close);
      finish();
    };
  });

  function finish() {
    if (disposed) return;
    disposed = true;
    void room?.disconnect().catch(() => undefined);
    if (joined) void leaveCall(channelUid, sessionUid).catch(() => undefined);
  }

  async function connect() {
    status = 'joining';
    failure = '';
    let connecting: Room | undefined;
    try {
      if (!window.isSecureContext) throw new Error('Seminars require a secure HTTPS connection.');
      // Load the media SDK only when a seminar is opened.
      const { Room, RoomEvent, Track, VideoPresets } = await import('livekit-client');
      if (disposed) return;
      if (!joined) {
        const state = await joinCall(channelUid, 'seminar', sessionUid);
        if (disposed) {
          void leaveCall(channelUid, sessionUid).catch(() => undefined);
          return;
        }
        joined = true;
        roomLimit = state.max_participants;
      }
      const grant = await seminarToken(channelUid, sessionUid);
      if (disposed) return;
      presenter = grant.presenter;
      const active = connecting = new Room({
        adaptiveStream: true,
        dynacast: true,
        videoCaptureDefaults: { resolution: VideoPresets.h720.resolution },
        audioCaptureDefaults: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      });
      room = active;
      const current = () => !disposed && room === active;
      const refresh = () => {
        if (!current()) return;
        const local = active.localParticipant;
        microphone = local.isMicrophoneEnabled;
        camera = local.isCameraEnabled;
        sharing = local.isScreenShareEnabled;
        participantCount = active.remoteParticipants.size + 1;
        enableAudio = !active.canPlaybackAudio;
        const participants = presenter ? [local] : [...active.remoteParticipants.values()];
        const visuals = participants.map(participant => {
          const screen = participant.getTrackPublication(Track.Source.ScreenShare);
          const webcam = participant.getTrackPublication(Track.Source.Camera);
          return (screen && !screen.isMuted ? screen.track : undefined) ??
            (webcam && !webcam.isMuted ? webcam.track : undefined);
        });
        // Avoid capturing our own live share recursively when sharing a monitor.
        videoTrack = presenter && sharing ? undefined : visuals.find(Boolean);
        audioTracks = [...active.remoteParticipants.values()].flatMap(participant =>
          [...participant.audioTrackPublications.values()].flatMap(publication => publication.track ? [publication.track] : []));
      };
      for (const event of [RoomEvent.TrackSubscribed, RoomEvent.TrackUnsubscribed,
        RoomEvent.TrackMuted, RoomEvent.TrackUnmuted, RoomEvent.LocalTrackPublished,
        RoomEvent.LocalTrackUnpublished, RoomEvent.ParticipantConnected,
        RoomEvent.ParticipantDisconnected, RoomEvent.AudioPlaybackStatusChanged]) {
        active.on(event, refresh);
      }
      active.on(RoomEvent.Reconnecting, () => { if (current()) status = 'reconnecting'; });
      active.on(RoomEvent.Reconnected, () => { if (current()) { status = 'connected'; refresh(); } });
      active.on(RoomEvent.Disconnected, () => {
        if (!current()) return;
        status = 'disconnected';
        participantCount = 0;
        enableAudio = false;
        microphone = camera = sharing = false;
        videoTrack = undefined;
        audioTracks = [];
      });
      const protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
      await active.connect(`${protocol}//${location.host}/mx/v1/seminar`, grant.token, { maxRetries: 1 });
      if (!current()) return;
      status = 'connected';
      refresh();
    } catch (reason) {
      await connecting?.disconnect().catch(() => undefined);
      if (disposed) return;
      status = 'disconnected';
      failure = connecting ? 'Could not connect to the seminar media server.' : callPermissionMessage(reason);
      if (joined) {
        joined = false;
        await leaveCall(channelUid, sessionUid).catch(() => undefined);
      }
    }
  }

  function play(element: HTMLMediaElement, track: Track) {
    track.attach(element);
    return { destroy: () => { track.detach(element); } };
  }

  async function changeMedia(kind: 'microphone' | 'camera' | 'screen') {
    const local = room?.localParticipant;
    if (!local || !presenter || status !== 'connected' || mediaBusy) return;
    mediaBusy = true;
    failure = '';
    try {
      if (kind === 'microphone') await local.setMicrophoneEnabled(!microphone);
      else if (kind === 'camera') await local.setCameraEnabled(!camera);
      else await local.setScreenShareEnabled(!sharing, { audio: true, selfBrowserSurface: 'exclude' });
    } catch (reason) { failure = callPermissionMessage(reason); }
    finally { mediaBusy = false; }
  }

  async function startAudio() {
    try { await room?.startAudio(); }
    catch { failure = 'The browser is blocking seminar audio.'; }
  }
</script>

<aside class="seminar" class:minimized aria-label={`Seminar in ${channelName}`}>
  <header>
    <div><strong>{channelName}</strong><small>Seminar · {presenter ? 'Presenter' : 'Audience'}</small></div>
    <button class="button small" aria-label={minimized ? 'Expand seminar' : 'Minimize seminar'} onclick={() => minimized = !minimized}>
      {#if minimized}<Maximize2 size={16} />{:else}<Minimize2 size={16} />{/if}
    </button>
    <button class="button small danger" aria-label="Leave seminar" onclick={() => { finish(); onEnded(); }}><PhoneOff size={16} /></button>
  </header>
  {#each audioTracks as track (track)}
    <audio use:play={track} autoplay></audio>
  {/each}
  {#if !minimized}
    <div class="seminar-stage">
      {#if status === 'joining'}<p role="status">Connecting to the seminar…</p>
      {:else if status === 'reconnecting'}<p role="status">Reconnecting media…</p>
      {:else if status === 'disconnected'}<p role="status">Media disconnected</p>
        <button class="button" onclick={() => void connect()}>Reconnect</button>
      {:else if videoTrack}
        {#key videoTrack}<video use:play={videoTrack} autoplay playsinline muted controls></video>{/key}
      {:else}<p>{sharing ? 'You are sharing your screen.' : presenter ? 'Turn on your camera or share your screen when ready.' : 'Waiting for the presenter to share video.'}</p>{/if}
    </div>
    {#if failure}<p class="seminar-error" role="alert">{failure}</p>{/if}
    <footer>
      <span role="status">{status === 'connected' ? `${participantCount} connected · ` : ''}{roomLimit} seats</span>
      {#if enableAudio}<button class="button small" onclick={() => void startAudio()}><Volume2 size={16} /> Enable audio</button>{/if}
      {#if presenter}
        <button class="button small" disabled={status !== 'connected' || mediaBusy} aria-label={microphone ? 'Mute microphone' : 'Unmute microphone'} onclick={() => void changeMedia('microphone')}>{#if microphone}<Mic size={16} />{:else}<MicOff size={16} />{/if}</button>
        <button class="button small" disabled={status !== 'connected' || mediaBusy} aria-label={camera ? 'Turn camera off' : 'Turn camera on'} onclick={() => void changeMedia('camera')}>{#if camera}<Video size={16} />{:else}<VideoOff size={16} />{/if}</button>
        <button class="button small" disabled={status !== 'connected' || mediaBusy} aria-pressed={sharing} aria-label={sharing ? 'Stop screen sharing' : 'Share screen'} onclick={() => void changeMedia('screen')}><MonitorUp size={16} /></button>
      {/if}
    </footer>
  {/if}
</aside>

<style>
  .seminar { position: fixed; inset: auto 1rem 1rem auto; width: min(38rem, calc(100% - 2rem)); z-index: 110; color: var(--text); background: var(--surface); border: 1px solid var(--line-strong); border-radius: var(--card-radius); box-shadow: var(--shadow-dialog); overflow: hidden; }
  .seminar.minimized { width: min(23rem, calc(100% - 2rem)); }
  header, footer { display: flex; align-items: center; gap: .55rem; padding: .7rem .8rem; }
  header { border-bottom: 1px solid var(--line); }
  header div { flex: 1; min-width: 0; }
  header strong { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small, footer span { color: var(--muted); font-size: .8rem; }
  footer { flex-wrap: wrap; border-top: 1px solid var(--line); }
  footer span { margin-inline-end: auto; }
  .seminar-stage { display: grid; place-content: center; place-items: center; min-height: 9rem; background: var(--surface-2); text-align: center; }
  .seminar-stage p { padding-inline: .75rem; }
  .seminar-stage video { display: block; max-width: 100%; width: 38rem; max-height: 56dvh; background: #101217; }
  .seminar-error { margin: 0; padding: .65rem .8rem; color: var(--danger); }
</style>
