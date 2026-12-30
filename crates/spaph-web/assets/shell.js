// Live spaph shell: pairing, status, audio/MIDI settings, rigs, sessions, scenes and plugins.
async function shellApi(path, opts = {}) {
  const res = await fetch(path, {
    headers: { 'Content-Type': 'application/json', ...(opts.headers || {}) },
    ...opts,
  });
  const text = await res.text();
  let body = null;
  try { body = text ? JSON.parse(text) : null; } catch { body = null; }
  if (!res.ok || !body || body.ok !== true) {
    const msg = body?.error?.message || body?.error || `HTTP ${res.status}`;
    const err = new Error(msg);
    err.status = res.status;
    throw err;
  }
  return body.data;
}

function shellApp() {
  return {
    tab: 'parameters',
    view: 'host',
    gig: { screen: 'scenes', scene: null, idx: null, sheetHtml: '', warnings: [], error: '', busy: false },
    vnc: { connected: false, connecting: false, password: '', mode: 'cursor' },
    loading: false,
    restarting: false,
    knobDrag: null,
    knobPending: {},
    needsPairing: false,
    pairCode: '',
    connected: false,
    ws: null,
    version: '',
    messages: [],
    messagesOpen: false,
    nextMessageId: 1,
    status: { rig: null, scene: null, session: null, audio_output: null, supervised: false, midi_bindings: [] },
    rigs: [], sessions: [], scenes: [],
    backends: [], currentBackend: '', sampleRate: null, bufferSize: null,
    audioOutputs: [], midiInputs: [],
    defaults: { audio_output: '' },
    autoConnect: localStorage.getItem('spaph.autoConnect') !== '0',
    loaded: [], available: [], q: '', favoritesOnly: false,
    meters: {},
    presetModal: {
      open: false, plugin: null, sessionPreset: null, items: [],
      captureOpen: false, captureName: '', busy: false, error: '',
    },
    pluginsModal: { open: false, error: '', busy: false },
    confirmModal: { open: false, title: '', message: '', confirmLabel: 'OK', danger: false },
    _confirmResolve: null,
    rigModal: { open: false, name: '', busy: false, error: '' },
    rigLoadModal: { open: false, busy: false, error: '' },
    sessionModal: { open: false, name: '', overwrite: false, busy: false, error: '' },
    audioModal: { open: false, plugin: null, connectTo: '', busy: false, error: '' },
    midiModal: {
      open: false, plugin: null, routes: [], busy: false, error: '',
      form: { bus: '', channel: '', noteMin: '', noteMax: '', filter: 'all', transpose: '' },
    },
    midiChannels: Array.from({ length: 16 }, (_, i) => i + 1),
    backing: {
      status: { file: null, state: 'Stopped', position_secs: 0, duration_secs: null, volume_db: 0, dir_configured: false },
      tracks: [],
      playAlong: localStorage.getItem('spaph.backingPlayAlong') !== '0',
      countInLeft: null, countInTimer: null, seekPos: null, volumePos: null, busy: false,
      notifiedProblem: null, loaded: false,
    },
    drawerOpen: false,
    transport: {
      status: { state: 'Stopped', bpm: 120, time_signature_numerator: 4, time_signature_denominator: 4, position_beats: 0, position_samples: 0 },
      busy: false,
      bpmPos: null,
      timeNumerators: Array.from({ length: 15 }, (_, i) => i + 2),
      timeDenominators: [2, 4, 8, 16],
    },

    async init() {
      const params = new URLSearchParams(location.search);
      const wanted = params.get('tab');
      if (['parameters', 'plugins', 'session', 'scene'].includes(wanted)) this.tab = wanted;
      const wantedView = params.get('view');
      if (['host', 'gig', 'engines'].includes(wantedView)) this.view = wantedView;
      else if (['host', 'gig', 'engines'].includes(localStorage.getItem('spaph.view'))) {
        this.view = localStorage.getItem('spaph.view');
      }
      await this.refreshAll();
      if (!this.needsPairing) this.connectEvents();
    },

    notify(level, text) {
      const id = this.nextMessageId++;
      this.messages.unshift({ id, level, text });
      if (this.messages.length > 50) this.messages.pop();
      // Informational/success messages fade after a few seconds; warnings and
      // errors stay until dismissed.
      if (level === 'ok' || level === 'info') {
        setTimeout(() => this.dismissMessage(id), 4000);
      }
    },
    latestMessage() {
      return this.messages[0] || null;
    },
    dismissMessage(id) {
      this.messages = this.messages.filter(m => m.id !== id);
      if (!this.messages.length) this.messagesOpen = false;
    },

    async pair() {
      this.loading = true;
      try {
        await shellApi('/api/v1/pair', {
          method: 'POST',
          body: JSON.stringify({ code: this.pairCode }),
        });
        this.pairCode = '';
        this.needsPairing = false;
        this.notify('ok', 'Paired');
        await this.refreshAll();
        this.connectEvents();
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.loading = false;
      }
    },

    async refreshAll() {
      this.loading = true;
      try {
        await Promise.all([
          this.loadStatus(),
          this.loadDevices(),
          this.loadDefaults(),
          this.loadRigs(),
          this.loadSessions(),
          this.loadScenes(),
          this.loadPlugins(),
          this.loadBacking(),
          this.loadTransport(),
        ]);
        this.needsPairing = false;
      } catch (e) {
        if (e.status === 401) {
          this.needsPairing = true;
        } else {
          this.notify('error', e.message);
        }
      } finally {
        this.loading = false;
      }
    },

    // ---- status -----------------------------------------------------------
    async loadStatus() {
      this.applyStatus(await shellApi('/api/v1/status'));
    },
    applyStatus(s) {
      if (!s || !('midi_bindings' in s)) return;
      this.status = s;
      if (s.version) this.version = s.version;
      // The Audio device dropdown shows the live device: mirror it from
      // status so a rig load (which sets the device live, without touching
      // persisted defaults) is reflected immediately.
      this.defaults.audio_output = (!s.audio_output || s.audio_output === 'default')
        ? '' : s.audio_output;
      this.notifyBackingProblems();
    },

    // ---- restart -----------------------------------------------------------
    // Ask spaph to exit with the restart code (75); the launcher
    // (start.sh/start.bat) is what actually relaunches it, so this only works
    // when supervised — the button stays disabled otherwise. Poll /status
    // (failures are expected while spaph is down) and reload once it answers;
    // the pairing cookie is persisted server-side, so no re-pairing is needed.
    async restartSpaph() {
      if (this.restarting || !this.status.supervised) return;
      const confirmed = await this.askConfirm({
        title: 'Restart spaph?',
        message: 'Audio will stop while spaph restarts. The startup script will rerun; anything not saved in a session or rig will be lost.',
        confirmLabel: 'Restart',
        danger: true,
      });
      if (!confirmed) return;
      this.restarting = true;
      try {
        await shellApi('/api/v1/system/restart', { method: 'POST' });
      } catch (e) {
        // The process may already be going down; polling below decides.
      }
      // The dying instance keeps answering /status until it actually exits,
      // so reloading on the first success can strand this page on a dead
      // server. Only reload after a failure has been observed (the process
      // went down) and a later poll succeeds again (the new instance is up).
      let sawDown = false;
      // Generous: shutdown (up to its 6s timeout) plus a full cold start
      // (audio backend init + startup script/plugin loads) exceeds 30s on
      // slower rigs, notably Windows/ASIO.
      const deadline = Date.now() + 120000;
      while (Date.now() < deadline) {
        await new Promise(resolve => setTimeout(resolve, 500));
        try {
          await shellApi('/api/v1/status');
          if (sawDown) {
            window.location.reload();
            return;
          }
        } catch (e) { sawDown = true; }
      }
      this.restarting = false;
      this.notify('error', 'spaph did not come back within 2 minutes');
    },

    // ---- devices and defaults --------------------------------------------
    async loadDevices() {
      const [midi, audio, backends] = await Promise.all([
        shellApi('/api/v1/midi/inputs'),
        shellApi('/api/v1/audio/outputs'),
        shellApi('/api/v1/audio/backends'),
      ]);
      this.midiInputs = midi || [];
      this.audioOutputs = audio || [];
      this.backends = backends?.backends || [];
      this.sampleRate = backends?.sample_rate ?? null;
      this.bufferSize = backends?.buffer_size ?? null;
      this.currentBackend = (this.backends.find(b => b.in_use) || {}).name || '';
    },
    async loadDefaults() {
      const d = await shellApi('/api/v1/defaults');
      // Once status has synced the live device into defaults, don't let
      // the persisted value (loaded concurrently by refreshAll) clobber it.
      if (this.status.audio_output == null) {
        this.defaults = { audio_output: d.audio_output || '' };
      }
    },
    async saveDefaults() {
      try {
        const d = await shellApi('/api/v1/defaults', {
          method: 'PUT',
          body: JSON.stringify({ audio_output: this.defaults.audio_output || null }),
        });
        this.defaults = { audio_output: d.audio_output || '' };
        await this.loadStatus();
        this.notify('ok', 'Defaults saved');
      } catch (e) {
        this.notify('error', e.message);
      }
    },
    /// midi1 auto-connect needs a real device bound to the bus.
    midi1Bound() {
      const bus = this.status.midi_bindings.find(b => b.bus === 'midi1');
      return !!bus?.device;
    },
    setAutoConnect(value) {
      this.autoConnect = value;
      localStorage.setItem('spaph.autoConnect', value ? '1' : '0');
    },

    // ---- host transport ---------------------------------------------------
    async loadTransport() {
      try {
        this.transport.status = await shellApi('/api/v1/transport');
      } catch (e) {
        if (e.status !== 401) this.notify('error', e.message);
      }
    },
    async transportPost(action, payload = null) {
      this.transport.busy = true;
      try {
        const opts = { method: 'POST' };
        if (payload) opts.body = JSON.stringify(payload);
        const data = await shellApi('/api/v1/transport/' + action, opts);
        if (data) this.transport.status = data;
        return data;
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.transport.busy = false;
      }
    },
    // The tempo slider keeps a local value while dragging: periodic
    // transport.changed pushes would otherwise snap it back mid-drag
    // (same pattern as the playalong volume slider).
    transportBpm() {
      return this.transport.bpmPos ?? this.transport.status.bpm;
    },
    transportBpmInput(value) {
      this.transport.bpmPos = Number(value);
    },
    async transportSetBpm(value) {
      this.transport.bpmPos = Number(value);
      await this.transportPost('bpm', { bpm: Number(value) });
      this.transport.bpmPos = null;
    },
    async transportSetTimeSignature(numerator, denominator) {
      await this.transportPost('time', { numerator, denominator });
    },

    // ---- rotary knobs (drawer) --------------------------------------------
    // Generic knob engine over the same shadow/commit handler pairs the
    // faders use: `input` fires continuously while dragging, `commit` on
    // release (mirrors @input/@change on the range inputs). Drag vertically
    // (150px = full range, Shift = fine/slow), mouse wheel, or arrow keys.
    knobSpec(kind) {
      if (kind === 'bpm') return { min: 40, max: 180, step: 1, disabled: this.transport.busy,
        get: () => Number(this.transportBpm()),
        input: v => this.transportBpmInput(v), commit: v => this.transportSetBpm(v) };
      if (kind === 'volume') return { min: -60, max: 6, step: 0.5, disabled: this.backing.busy,
        get: () => Number(this.backingVolume()),
        input: v => this.backingVolumeInput(v), commit: v => this.backingSetGain(v) };
      return { min: 0, max: Number(this.backing.status.duration_secs) || 0, step: 0.1,
        disabled: !this.backing.status.file || !this.backing.status.duration_secs,
        get: () => Number(this.backingProgress()) || 0,
        input: v => this.backingSeekInput(v), commit: v => this.backingSeekCommit(v) };
    },
    knobFraction(kind) {
      const s = this.knobSpec(kind);
      if (!(s.max > s.min)) return 0;
      const t = (s.get() - s.min) / (s.max - s.min);
      return Math.min(1, Math.max(0, t));
    },
    knobRotation(kind) { return -135 + 270 * this.knobFraction(kind); },
    knobClamp(s, v) {
      const stepped = Math.round(v / s.step) * s.step;
      return Math.min(s.max, Math.max(s.min, Math.round(stepped * 1000) / 1000));
    },
    knobDown(e, kind) {
      const s = this.knobSpec(kind);
      if (s.disabled || s.max <= s.min) return;
      this.knobDrag = { kind, startY: e.clientY, startVal: s.get(), fine: e.shiftKey };
      e.currentTarget?.focus?.();
      try { e.currentTarget?.setPointerCapture?.(e.pointerId); } catch (err) { /* inactive pointer: drag still tracks via element handlers */ }
      e.preventDefault();
    },
    knobMove(e) {
      if (!this.knobDrag) return;
      const s = this.knobSpec(this.knobDrag.kind);
      // Fine mode is latched at pointer-down: toggling Shift mid-drag would
      // rescale the distance already travelled and jump the value.
      const travel = this.knobDrag.fine ? 600 : 150;
      const v = this.knobDrag.startVal + ((this.knobDrag.startY - e.clientY) / travel) * (s.max - s.min);
      s.input(this.knobClamp(s, v));
    },
    knobCommit(kind, v, force = false) {
      // Wheel/keyboard commits are fire-and-forget; drop further ticks while
      // one is in flight so they cannot recompute from stale status (the
      // commit handlers clear their shadow value synchronously). Pending is
      // per-kind (token-compared so a forced commit is not cleared early by
      // the commit it superseded). Drag release passes force=true: the
      // dragged shadow must always reach the server.
      if (this.knobPending[kind] && !force) return;
      const token = {};
      this.knobPending[kind] = token;
      Promise.resolve(this.knobSpec(kind).commit(v)).finally(() => {
        if (this.knobPending[kind] === token) delete this.knobPending[kind];
      });
    },
    knobUp(e) {
      if (!this.knobDrag) return;
      const s = this.knobSpec(this.knobDrag.kind);
      const kind = this.knobDrag.kind;
      this.knobDrag = null;
      this.knobCommit(kind, s.get(), true);
    },
    knobWheel(e, kind) {
      const s = this.knobSpec(kind);
      if (s.disabled || s.max <= s.min || this.knobPending[kind]) return;
      const dir = e.deltaY < 0 ? 1 : -1;
      const v = this.knobClamp(s, s.get() + dir * s.step * (e.shiftKey ? 1 : 4));
      s.input(v);
      this.knobCommit(kind, v);
    },
    knobKey(e, kind) {
      const s = this.knobSpec(kind);
      if (s.disabled || s.max <= s.min || this.knobPending[kind]) return;
      let v = null;
      if (['ArrowUp', 'ArrowRight', 'PageUp'].includes(e.key)) v = s.get() + s.step * (e.shiftKey ? 10 : 1) * (e.key === 'PageUp' ? 10 : 1);
      else if (['ArrowDown', 'ArrowLeft', 'PageDown'].includes(e.key)) v = s.get() - s.step * (e.shiftKey ? 10 : 1) * (e.key === 'PageDown' ? 10 : 1);
      else if (e.key === 'Home') v = s.min;
      else if (e.key === 'End') v = s.max;
      if (v == null) return;
      e.preventDefault();
      v = this.knobClamp(s, v);
      s.input(v);
      this.knobCommit(kind, v);
    },

    // ---- backing tracks (playalong) --------------------------------------
    fmtTime(secs) {
      if (secs == null || !isFinite(secs)) return '–:--';
      const s = Math.max(0, Math.round(secs));
      return Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
    },
    async loadBacking() {
      try {
        const [tracks, status] = await Promise.all([
          shellApi('/api/v1/backing/tracks'),
          shellApi('/api/v1/backing'),
        ]);
        this.backing.tracks = tracks || [];
        if (status) this.backing.status = status;
        this.backing.loaded = true;
        this.notifyBackingProblems();
      } catch (e) {
        if (e.status !== 401) this.notify('error', e.message);
      }
    },
    // The scene entry attached to the loaded session, if it has playalong tracks.
    sessionBackingEntry() {
      const sid = this.status.session?.id;
      if (!sid) return null;
      return (this.status.scene?.entries || [])
        .find(e => e.session_id === sid && (e.play_along || []).length > 0) || null;
    },
    backingComboValue() {
      const entry = this.sessionBackingEntry();
      if (!entry) return null;
      const file = this.backing.status.file;
      return entry.play_along.some(i => i.file === file) ? file : entry.play_along[0].file;
    },
    backingComboItem() {
      const file = this.backingComboValue();
      return this.sessionBackingEntry()?.play_along.find(i => i.file === file) || null;
    },
    // Per docs/architecture.md, user feedback goes through the footer message
    // band (notify()), not view-rendered areas. Report a missing backing setup
    // once per distinct problem; re-arm when it clears.
    notifyBackingProblems() {
      if (!this.backing.loaded) return; // avoid alarming on the pre-fetch default status
      const st = this.backing.status;
      let key = null, level = 'error', text = null;
      if (!st.file) {
        if (!st.dir_configured) {
          key = 'backing:no-dir';
          level = 'warn';
          text = 'No backing_dir in config — playalong tracks cannot be found';
        } else {
          const item = this.backingComboItem();
          if (item && !item.exists) {
            key = 'backing:missing:' + item.file;
            text = `Playalong track not found: ${item.file} (check backing_dir)`;
          }
        }
      }
      if (key) {
        if (key !== this.backing.notifiedProblem) this.notify(level, text);
        this.backing.notifiedProblem = key;
      } else {
        this.backing.notifiedProblem = null;
      }
    },
    // Play is usable when a track is loaded, or when the combo's track can be loaded by pressing it.
    backingCanPlay() {
      return !!this.backing.status.file || !!this.backingComboItem()?.exists;
    },
    async backingComboChange(file) {
      const item = this.sessionBackingEntry()?.play_along.find(i => i.file === file);
      if (item) await this.backingLoadVersion(item);
    },
    // With count-in on, a freshly loaded session starts its playalong track
    // (already-loaded track, else the entry's first version) after the count-in.
    async maybeAutoplayBacking() {
      if (!this.backing.playAlong) return;
      const entry = this.sessionBackingEntry();
      if (!entry) return;
      // A session load unloads the backing track server-side, so the cached
      // status can claim a file that is no longer loaded (e.g. after a scene
      // restart). Re-fetch before deciding whether the track needs loading.
      try {
        this.backing.status = await shellApi('/api/v1/backing');
      } catch (e) {
        this.notify('error', e.message);
        return;
      }
      const item = entry.play_along.find(i => i.file === this.backing.status.file) || entry.play_along[0];
      if (!item.exists) return;
      this.cancelCountIn();
      if (this.backing.status.file !== item.file) {
        const loaded = await this.backingPost('/api/v1/backing/load', { file: item.file });
        if (!loaded) return;
      }
      const begun = await this.backingPost('/api/v1/backing/begin');
      if (!begun) return;
      this.startCountIn();
    },
    backingFileLabel(file) {
      return (file || '').split('/').pop().replace(/\.[^.]+$/, '');
    },
    backingProgress() {
      return this.backing.seekPos ?? this.backing.status.position_secs ?? 0;
    },
    backingRemaining() {
      const d = this.backing.status.duration_secs;
      return d == null ? null : Math.max(0, d - this.backingProgress());
    },
    async backingPost(path, body) {
      this.backing.busy = true;
      try {
        const data = await shellApi(path, {
          method: 'POST',
          body: body ? JSON.stringify(body) : undefined,
        });
        if (data) this.backing.status = data;
        return data;
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.backing.busy = false;
      }
    },
    cancelCountIn() {
      if (this.backing.countInTimer) {
        clearInterval(this.backing.countInTimer);
        this.backing.countInTimer = null;
      }
      this.backing.countInLeft = null;
    },
    startCountIn() {
      this.cancelCountIn();
      this.backing.countInLeft = 2; // fixed 2s count-in
      this.backing.countInTimer = setInterval(() => {
        this.backing.countInLeft = Math.max(0, this.backing.countInLeft - 0.2);
        if (this.backing.countInLeft <= 0) {
          this.cancelCountIn();
          this.backingPost('/api/v1/backing/play');
        }
      }, 200);
    },
    async backingPlayPause() {
      if (this.backing.countInLeft != null) {
        this.cancelCountIn();
        return;
      }
      if (this.backing.status.state === 'Playing') {
        await this.backingPost('/api/v1/backing/pause');
        return;
      }
      if (!this.backing.status.file) {
        // Nothing loaded yet (e.g. single-track combo, already selected): load the combo
        // track first, then play it (with count-in, as it starts at the beginning).
        const item = this.backingComboItem();
        if (!item?.exists) return;
        const loaded = await this.backingPost('/api/v1/backing/load', { file: item.file });
        if (!loaded) return;
        if (this.backing.playAlong) {
          this.startCountIn();
          return;
        }
        await this.backingPost('/api/v1/backing/play');
        return;
      }
      // Count-in only when starting from the beginning; resuming mid-song is immediate.
      if (this.backing.playAlong && this.backingProgress() <= 0) {
        this.startCountIn();
        return;
      }
      await this.backingPost('/api/v1/backing/play');
    },
    async backingStop() {
      this.cancelCountIn();
      await this.backingPost('/api/v1/backing/stop');
    },
    async backingBegin() {
      this.cancelCountIn();
      await this.backingPost('/api/v1/backing/begin');
    },
    async backingSeekDelta(delta) {
      this.cancelCountIn();
      await this.backingPost('/api/v1/backing/seek', { delta_secs: delta });
    },
    backingSeekInput(value) {
      this.backing.seekPos = Number(value);
    },
    async backingSeekCommit(value) {
      this.backing.seekPos = null;
      this.cancelCountIn();
      await this.backingPost('/api/v1/backing/seek', { position_secs: Number(value) });
    },
    // The volume slider keeps a local value while dragging: periodic
    // backing.changed status pushes would otherwise snap it back mid-drag.
    backingVolume() {
      return this.backing.volumePos ?? this.backing.status.volume_db;
    },
    backingVolumeInput(value) {
      this.backing.volumePos = Number(value);
    },
    async backingSetGain(value) {
      this.backing.volumePos = Number(value);
      await this.backingPost('/api/v1/backing/gain', { db: Number(value) });
      this.backing.volumePos = null;
    },
    async backingLoadVersion(item) {
      if (!item.exists) return;
      this.cancelCountIn();
      await this.backingPost('/api/v1/backing/load', { file: item.file });
    },
    setBackingPlayAlong(value) {
      this.backing.playAlong = value;
      localStorage.setItem('spaph.backingPlayAlong', value ? '1' : '0');
      if (!value) this.cancelCountIn();
    },

    // ---- MIDI bus bindings ----------------------------------------------
    async bindMidi(bus, device) {
      this.loading = true;
      try {
        const status = device
          ? await shellApi('/api/v1/midi/bindings/' + encodeURIComponent(bus), {
              method: 'PUT',
              body: JSON.stringify({ device }),
            })
          : await shellApi('/api/v1/midi/bindings/' + encodeURIComponent(bus), { method: 'DELETE' });
        this.applyStatus(status);
        this.notify('ok', device ? `${bus} bound to ${device}` : `${bus} unbound`);
      } catch (e) {
        this.notify('error', e.message);
        await this.loadStatus();
      } finally {
        this.loading = false;
      }
    },

    // ---- rigs -------------------------------------------------------------
    async loadRigs() {
      this.rigs = await shellApi('/api/v1/rigs');
    },
    openRigLoad() {
      this.closeModals('rigLoadModal');
      this.rigLoadModal = { open: true, busy: false, error: '' };
      this.loadRigs().catch(e => this.notify('error', e.message));
    },
    closeRigLoad() {
      this.rigLoadModal.open = false;
    },
    async applyRigFromModal(id) {
      if (!id) return;
      this.rigLoadModal.busy = true;
      this.rigLoadModal.error = '';
      try {
        const status = await shellApi('/api/v1/rigs/' + encodeURIComponent(id) + '/apply', { method: 'POST' });
        this.applyStatus(status);
        this.notify('ok', `Rig “${status.rig?.name || id}” applied`);
        this.rigLoadModal.open = false;
        await Promise.all([this.loadSessions(), this.loadScenes(), this.loadDevices()]);
      } catch (e) {
        this.rigLoadModal.error = e.message;
      } finally {
        this.rigLoadModal.busy = false;
      }
    },
    async deleteRig(r) {
      if (!r?.id || this.rigLoadModal.busy) return;
      const confirmed = await this.askConfirm({
        title: 'Delete rig?',
        message: `Delete rig “${r.name}”? This removes its script file.`,
        confirmLabel: 'Delete',
        danger: true,
      });
      if (!confirmed) return;
      this.rigLoadModal.busy = true;
      this.rigLoadModal.error = '';
      try {
        await shellApi('/api/v1/rigs/' + encodeURIComponent(r.id), { method: 'DELETE' });
        this.notify('ok', `Rig “${r.name}” deleted`);
        await Promise.all([this.loadRigs(), this.loadStatus()]);
      } catch (e) {
        this.rigLoadModal.error = e.message;
      } finally {
        this.rigLoadModal.busy = false;
      }
    },
    openRigSave() {
      this.closeModals('rigModal');
      this.rigModal = { open: true, name: '', busy: false, error: '' };
      Alpine.nextTick(() => document.getElementById('rig-name')?.focus());
    },
    closeRigSave() {
      this.rigModal.open = false;
    },
    async saveRig() {
      const name = this.rigModal.name.trim();
      if (!name) return;
      this.rigModal.busy = true;
      this.rigModal.error = '';
      try {
        const r = await shellApi('/api/v1/rigs', { method: 'POST', body: JSON.stringify({ name }) });
        this.notify('ok', `Rig “${r.rig?.name || name}” saved`);
        this.rigModal.open = false;
        await this.loadRigs();
      } catch (e) {
        this.rigModal.error = e.message;
      } finally {
        this.rigModal.busy = false;
      }
    },

    // ---- sessions ---------------------------------------------------------
    async loadSessions() {
      this.sessions = await shellApi('/api/v1/sessions');
    },
    async loadSession(s) {
      if (!s.loadable) return;
      this.cancelCountIn();
      this.loading = true;
      try {
        const status = await shellApi('/api/v1/sessions/' + encodeURIComponent(s.id) + '/load', { method: 'POST' });
        this.applyStatus(status);
        this.notify('ok', `Session “${s.name}” loaded`);
        await this.loadLoaded();
        await this.maybeAutoplayBacking();
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.loading = false;
      }
    },
    openSessionSave() {
      this.closeModals('sessionModal');
      this.sessionModal = { open: true, name: '', overwrite: false, busy: false, error: '' };
      Alpine.nextTick(() => document.getElementById('session-name')?.focus());
    },
    closeSessionSave() {
      this.sessionModal.open = false;
    },
    async saveSession() {
      const name = this.sessionModal.name.trim();
      if (!name) return;
      this.sessionModal.busy = true;
      this.sessionModal.error = '';
      try {
        const r = await shellApi('/api/v1/sessions/save', {
          method: 'POST',
          body: JSON.stringify({ name, overwrite: this.sessionModal.overwrite }),
        });
        this.notify(r.warnings?.length ? 'warn' : 'ok', `Session saved: ${r.saved}`);
        this.sessionModal.open = false;
        await this.loadSessions();
      } catch (e) {
        this.sessionModal.error = e.message;
      } finally {
        this.sessionModal.busy = false;
      }
    },

    // ---- scenes -----------------------------------------------------------
    async loadScenes() {
      this.scenes = await shellApi('/api/v1/scenes');
    },
    async startScene(sc) {
      this.cancelCountIn();
      this.loading = true;
      try {
        const status = await shellApi('/api/v1/scenes/' + encodeURIComponent(sc.id) + '/start', { method: 'POST' });
        this.applyStatus(status);
        this.notify('ok', `Scene “${sc.name}” started`);
        await Promise.all([this.loadSessions(), this.loadLoaded()]);
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.loading = false;
      }
    },
    async endScene() {
      this.cancelCountIn();
      this.loading = true;
      try {
        const status = await shellApi('/api/v1/scenes/end', { method: 'POST' });
        this.applyStatus(status);
        this.notify('ok', 'Scene ended');
        await Promise.all([this.loadSessions(), this.loadLoaded()]);
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.loading = false;
      }
    },

    // ---- Gig view ---------------------------------------------------------
    setView() {
      localStorage.setItem('spaph.view', this.view);
      this.closeModals();
      if (this.view !== 'engines') this.disconnectVnc();
    },
    statusColor(status) {
      const key = (status || '').trim().toLowerCase();
      return {
        'not started': 'pink',
        'in progress': 'orange',
        'ok mike': 'lightgreen',
        'rehearsed': 'green',
      }[key] || '#bbb';
    },
    isActiveEntry(entry) {
      return !!entry?.session_id && this.status.session?.id === entry.session_id;
    },
    // Scene list -> confirm/start -> setlist (like live-session's gig list).
    async openScene(sc) {
      if (this.status.scene?.id === sc.id) {
        this.gig.scene = sc;
        this.gig.screen = 'setlist';
        this.gig.idx = null;
        this.gig.sheetHtml = '';
        return;
      }
      const confirmed = await this.askConfirm({
        title: 'Start scene?',
        message: `Start scene “${sc.name}”? Its plugins will be preloaded.`,
        confirmLabel: 'Start',
      });
      if (!confirmed) return;
      await this.startScene(sc);
      if (this.status.scene?.id !== sc.id) return; // start failed; already notified
      await this.loadScenes();
      this.gig.scene = this.scenes.find(s => s.id === sc.id) || sc;
      this.gig.screen = 'setlist';
      this.gig.idx = null;
      this.gig.sheetHtml = '';
    },
    gigBack() {
      if (this.gig.screen === 'sheet') this.gig.screen = 'setlist';
      else if (this.gig.screen === 'setlist') this.gig.screen = 'scenes';
    },
    async stepEntry(delta) {
      const next = (this.gig.idx ?? -1) + delta;
      if (!this.gig.scene || next < 0 || next >= this.gig.scene.entries.length) return;
      await this.openEntry(next);
    },
    // Setlist tap: load the entry's session (if any) and show its sheet.
    async openEntry(idx) {
      const sc = this.gig.scene;
      if (!sc || this.gig.busy) return;
      this.cancelCountIn();
      this.gig.busy = true;
      try {
        const data = await shellApi(
          `/api/v1/scenes/${encodeURIComponent(sc.id)}/entries/${idx}/open`,
          { method: 'POST' },
        );
        this.applyStatus(data.status);
        this.gig.idx = idx;
        this.gig.sheetHtml = data.sheet?.html || '';
        this.gig.warnings = data.sheet?.warnings || [];
        this.gig.error = data.sheet_error || '';
        this.gig.screen = 'sheet';
        if (data.session_error) this.notify('warn', data.session_error);
        else if (data.entry?.session_id) this.notify('ok', `Session “${data.entry.name}” loaded`);
        await this.loadLoaded().catch(() => {});
        if (data.entry?.session_id && !data.session_error) await this.maybeAutoplayBacking();
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.gig.busy = false;
      }
    },

    // ---- plugins ----------------------------------------------------------
    closeModals(keep) {
      // Closing a pending confirm programmatically cancels it, so callers
      // awaiting askConfirm() never hang.
      if (keep !== 'confirmModal' && this.confirmModal.open) this.closeConfirm(false);
      for (const key of ['presetModal', 'pluginsModal', 'rigModal', 'rigLoadModal', 'sessionModal', 'audioModal', 'midiModal']) {
        if (key !== keep) this[key].open = false;
      }
    },
    modalOpen() {
      return [this.presetModal, this.pluginsModal, this.rigModal, this.rigLoadModal, this.sessionModal, this.audioModal, this.midiModal, this.confirmModal]
        .some(m => m.open);
    },
    // In-app replacement for window.confirm(): resolves true only on the
    // confirm button; Cancel, ×, backdrop click and Escape resolve false.
    askConfirm({ title, message, confirmLabel = 'OK', danger = false }) {
      this.closeModals('confirmModal');
      this.confirmModal = { open: true, title: title || '', message, confirmLabel, danger };
      Alpine.nextTick(() => {
        const el = document.getElementById(danger ? 'confirm-cancel' : 'confirm-ok');
        el?.focus();
      });
      return new Promise(resolve => { this._confirmResolve = resolve; });
    },
    closeConfirm(confirmed) {
      this.confirmModal.open = false;
      const resolve = this._confirmResolve;
      this._confirmResolve = null;
      if (resolve) resolve(!!confirmed);
    },
    pluginLabel(id) {
      const p = this.loaded.find(x => x.id === id);
      return p ? (p.alias || p.name) : '#' + id;
    },
    otherPlugins() {
      return this.loaded.filter(p => p.id !== this.audioModal.plugin?.id);
    },
    feedsOf(id) {
      return id == null ? [] : this.loaded.filter(p => p.input_from === id);
    },
    meterFor(id) {
      return this.meters[id] || { rms: 0, peak: 0, clip: false };
    },
    meterPct(value) {
      const db = Math.max(-60, Math.min(0, Number(value) > 0 ? 20 * Math.log10(value) : -60));
      return ((db + 60) / 60) * 100;
    },
    gainDb(gain) {
      const g = Number(gain);
      return g <= 0.001 ? '−∞ dB' : (20 * Math.log10(g)).toFixed(1) + ' dB';
    },
    async setPluginGain(p) {
      try {
        const view = await shellApi('/api/v1/plugins/' + encodeURIComponent(p.id) + '/gain', {
          method: 'PUT',
          body: JSON.stringify({ gain: Number(p.gain) }),
        });
        const current = this.loaded.find(x => x.id === view.id);
        if (current) Object.assign(current, view);
      } catch (e) {
        this.notify('error', e.message);
        await this.loadLoaded();
      }
    },
    openAvailable() {
      this.closeModals('pluginsModal');
      this.pluginsModal = { open: true, error: '', busy: false };
      this.loadAvailable();
      this.loadLoaded().catch(e => this.notify('error', e.message));
    },
    closeAvailable() {
      this.pluginsModal.open = false;
    },
    isLoaded(p) {
      return this.loaded.some(x => x.plugin_id === p.plugin_id);
    },
    async loadPlugins() {
      await Promise.all([this.loadLoaded(), this.loadAvailable()]);
    },
    async loadLoaded() {
      this.loaded = await shellApi('/api/v1/plugins/loaded');
    },
    async loadAvailable() {
      try {
        const params = new URLSearchParams();
        if (this.q) params.set('q', this.q);
        if (this.favoritesOnly) params.set('favorite', '1');
        this.available = await shellApi('/api/v1/plugins/available' + (params.toString() ? '?' + params : ''));
        this.pluginsModal.error = '';
      } catch (e) {
        this.pluginsModal.error = e.message;
      }
    },
    // Rescan plugin_dirs on the server, then refresh the list in place
    // (current search/favorites filters are preserved by loadAvailable).
    async scanPlugins() {
      if (this.pluginsModal.busy) return;
      this.pluginsModal.busy = true;
      this.pluginsModal.error = '';
      try {
        const data = await shellApi('/api/v1/plugins/scan', { method: 'POST' });
        if (data?.warning) this.notify('warn', data.warning);
        else this.notify('ok', `Scanned ${data?.count ?? 0} plugins`);
        await this.loadAvailable();
      } catch (e) {
        this.pluginsModal.error = e.message;
        this.notify('error', e.message);
      } finally {
        this.pluginsModal.busy = false;
      }
    },
    async toggleFavorite(p) {
      try {
        if (p.favorite) {
          await shellApi('/api/v1/favorites/' + encodeURIComponent(p.plugin_id), { method: 'DELETE' });
        } else {
          await shellApi('/api/v1/favorites', {
            method: 'POST',
            body: JSON.stringify({ plugin_id: p.plugin_id }),
          });
        }
        await this.loadAvailable();
      } catch (e) {
        this.notify('error', e.message);
      }
    },
    async loadPlugin(p) {
      this.loading = true;
      try {
        const auto = this.autoConnect && this.midi1Bound();
        const data = await shellApi('/api/v1/plugins/load', {
          method: 'POST',
          body: JSON.stringify({ plugin_id: p.plugin_id, auto_connect: auto }),
        });
        for (const warning of data?.auto_connect?.warnings || []) this.notify('warn', warning);
        if (data?.plugin && !data.plugin.audio_armed && auto) {
          this.notify('warn', `Loaded ${data.plugin.name}, but it is not armed. Check audio output.`);
        } else {
          this.notify('ok', `Plugin “${data?.plugin?.name || p.name}” loaded${auto ? ' and auto-connected' : ''}`);
        }
        await this.loadLoaded();
      } catch (e) {
        this.pluginsModal.error = e.message;
        this.notify('error', e.message);
      } finally {
        this.loading = false;
      }
    },
    async unloadPlugin(p) {
      this.loading = true;
      try {
        await shellApi('/api/v1/plugins/' + encodeURIComponent(p.id), { method: 'DELETE' });
        this.notify('ok', `Plugin “${p.alias || p.name}” unloaded`);
        await this.loadLoaded();
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.loading = false;
      }
    },

    // ---- audio routing ----------------------------------------------------
    openAudioModal(p) {
      this.closeModals('audioModal');
      this.audioModal = {
        open: true, plugin: p, connectTo: '', busy: false, error: '',
      };
    },
    closeAudioModal() {
      this.audioModal.open = false;
    },
    syncAudioModal() {
      const p = this.loaded.find(x => x.id === this.audioModal.plugin?.id);
      if (!p) {
        this.audioModal.open = false;
        return;
      }
      this.audioModal.plugin = p;
    },
    async audioAction(action) {
      this.audioModal.busy = true;
      this.audioModal.error = '';
      try {
        await action();
        await this.loadLoaded();
        this.syncAudioModal();
      } catch (e) {
        this.audioModal.error = e.message;
        this.syncAudioModal();
      } finally {
        this.audioModal.busy = false;
      }
    },
    setAudioOutput(on) {
      const id = this.audioModal.plugin?.id;
      if (id == null) return;
      return this.audioAction(() =>
        shellApi(`/api/v1/plugins/${id}/audio/output`, { method: on ? 'PUT' : 'DELETE' }));
    },
    connectAudioLink() {
      const source = this.audioModal.plugin?.id;
      const target = Number(this.audioModal.connectTo);
      if (source == null || !target) return;
      return this.audioAction(async () => {
        await shellApi('/api/v1/audio/links', {
          method: 'POST',
          body: JSON.stringify({ source, target }),
        });
        this.audioModal.connectTo = '';
      });
    },
    disconnectAudioLink(target) {
      return this.audioAction(() =>
        shellApi('/api/v1/audio/links/' + target, { method: 'DELETE' }));
    },

    // ---- MIDI routing -----------------------------------------------------
    openMidiModal(p) {
      this.closeModals('midiModal');
      const firstBound = this.status.midi_bindings.find(b => b.device)?.bus
        || this.status.midi_bindings[0]?.bus || '';
      this.midiModal = {
        open: true, plugin: p, routes: [], busy: false, error: '',
        form: { bus: firstBound, channel: '', noteMin: '', noteMax: '', filter: 'all', transpose: '' },
      };
      this.loadMidiRoutes();
    },
    closeMidiModal() {
      this.midiModal.open = false;
    },
    async loadMidiRoutes() {
      const id = this.midiModal.plugin?.id;
      if (id == null) return;
      try {
        this.midiModal.routes = await shellApi(`/api/v1/plugins/${id}/midi`);
      } catch (e) {
        this.midiModal.error = e.message;
      }
    },
    async addMidiRoute() {
      const f = this.midiModal.form;
      const id = this.midiModal.plugin?.id;
      if (id == null || !f.bus) return;
      const body = { event_filter: f.filter };
      if (f.channel) body.channel = Number(f.channel);
      if (f.noteMin !== '' || f.noteMax !== '') {
        const lo = this.noteNumber(f.noteMin || 'C-1');
        const hi = this.noteNumber(f.noteMax || 'G9');
        if (lo == null || hi == null || lo > hi) {
          this.midiModal.error = 'Invalid note range: use names like C3 and C5';
          return;
        }
        body.note_min = lo;
        body.note_max = hi;
      }
      if (f.transpose !== '') body.transpose = Number(f.transpose);
      this.midiModal.busy = true;
      this.midiModal.error = '';
      try {
        const result = await shellApi(`/api/v1/plugins/${id}/midi/${encodeURIComponent(f.bus)}`, {
          method: 'PUT',
          body: JSON.stringify(body),
        });
        await Promise.all([this.loadMidiRoutes(), this.loadLoaded()]);
        if (result?.warning) this.notify('warn', result.warning);
        else this.notify('ok', `MIDI route ${f.bus} applied`);
        f.noteMin = ''; f.noteMax = ''; f.transpose = '';
      } catch (e) {
        this.midiModal.error = e.message;
      } finally {
        this.midiModal.busy = false;
      }
    },
    async removeMidiRoute(r) {
      const id = this.midiModal.plugin?.id;
      if (id == null) return;
      const query = r.channel == null ? '' : '?channel=' + r.channel;
      this.midiModal.busy = true;
      this.midiModal.error = '';
      try {
        await shellApi(`/api/v1/plugins/${id}/midi/${encodeURIComponent(r.bus)}${query}`, { method: 'DELETE' });
        await Promise.all([this.loadMidiRoutes(), this.loadLoaded()]);
      } catch (e) {
        this.midiModal.error = e.message;
      } finally {
        this.midiModal.busy = false;
      }
    },
    midiFilterLabel(f) {
      return f === 'NotesOnly' ? 'NOCC' : f === 'CcOnly' ? 'CC' : 'ALL';
    },
    /// Note name (C4 = 60) to MIDI number, or null when invalid.
    noteNumber(name) {
      const m = /^([A-Ga-g])([#b]?)(-?\d+)$/.exec((name || '').trim());
      if (!m) return null;
      const base = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 }[m[1].toUpperCase()];
      const acc = m[2] === '#' ? 1 : m[2] === 'b' ? -1 : 0;
      const n = (Number(m[3]) + 1) * 12 + base + acc;
      return n >= 0 && n <= 127 ? n : null;
    },
    noteName(n) {
      if (n == null) return '';
      const names = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'];
      return names[n % 12] + (Math.floor(n / 12) - 1);
    },
    midiSummary(r) {
      return [
        r.channel ? 'ch ' + r.channel : 'all ch',
        r.note_min == null ? 'all notes' : this.noteName(r.note_min) + '–' + this.noteName(r.note_max),
        this.midiFilterLabel(r.event_filter),
        r.transpose != null ? 'transpose ' + r.transpose : null,
      ].filter(Boolean).join(' · ');
    },

    // ---- presets ----------------------------------------------------------
    openPresets(p) {
      this.closeModals('presetModal');
      this.presetModal = {
        open: true, plugin: p, sessionPreset: null, items: [], captureOpen: false,
        captureName: '', busy: false, error: '',
      };
      this.loadPresetList();
    },
    closePresets() {
      this.presetModal.open = false;
    },
    async loadPresetList() {
      const p = this.presetModal.plugin;
      if (!p) return;
      try {
        const data = await shellApi(`/api/v1/plugins/${p.id}/preset-files`);
        this.presetModal.sessionPreset = data?.session || null;
        this.presetModal.items = data?.library || [];
      } catch (e) {
        this.presetModal.error = e.message;
      }
    },
    startCapture() {
      this.presetModal.captureOpen = true;
      this.presetModal.captureName = '';
      this.presetModal.error = '';
      Alpine.nextTick(() => document.getElementById('capture-name')?.focus());
    },
    cancelCapture() {
      this.presetModal.captureOpen = false;
      this.presetModal.captureName = '';
    },
    async capturePreset() {
      const p = this.presetModal.plugin;
      const name = this.presetModal.captureName.trim();
      if (!p || !name) return;
      this.presetModal.busy = true;
      this.presetModal.error = '';
      try {
        await shellApi(`/api/v1/plugins/${p.id}/preset-files`, {
          method: 'POST',
          body: JSON.stringify({ name }),
        });
        this.presetModal.captureOpen = false;
        this.presetModal.captureName = '';
        this.notify('ok', `Preset “${name}” saved`);
        await this.loadPresetList();
      } catch (e) {
        this.presetModal.error = e.message;
      } finally {
        this.presetModal.busy = false;
      }
    },
    async loadPreset(item) {
      const p = this.presetModal.plugin;
      if (!p || this.presetModal.busy) return;
      this.presetModal.busy = true;
      this.presetModal.error = '';
      try {
        await shellApi(`/api/v1/plugins/${p.id}/preset-files/load`, {
          method: 'POST',
          body: JSON.stringify({ preset_id: item.id }),
        });
        this.notify('ok', `Preset “${item.name}” loaded`);
      } catch (e) {
        this.presetModal.error = e.message;
      } finally {
        this.presetModal.busy = false;
      }
    },

    // ---- Engines view (VNC to the host desktop) ---------------------------
    // All user feedback goes through notify() (the footer message band);
    // views do not render their own status/message areas.
    async connectVnc() {
      if (this.vnc.connected || this.vnc.connecting) return;
      const screen = document.getElementById('vnc-screen');
      if (!screen) return;
      this.vnc.connecting = true;
      this.notify('info', 'Connecting…');
      this.resetVncView();
      try {
        if (!this._RFB) {
          const mod = await import('/vendor/novnc/core/rfb.js');
          this._RFB = mod.default;
        }
        const proto = location.protocol === 'https:' ? 'wss://' : 'ws://';
        const rfb = new this._RFB(screen, proto + location.host + '/api/v1/vnc/ws', {
          credentials: { password: this.vnc.password },
        });
        // Fit the desktop locally; never resize the host session.
        rfb.scaleViewport = true;
        rfb.resizeSession = false;
        this._rfb = rfb;
        this.attachVncGestures();
        rfb.addEventListener('connect', () => {
          this.vnc.connected = true;
          this.vnc.connecting = false;
          this.notify('ok', 'VNC connected');
          this._applyVncTransform();
        });
        let authFailed = false;
        rfb.addEventListener('disconnect', (e) => {
          const clean = e.detail?.clean;
          this.vnc.connected = false;
          this.vnc.connecting = false;
          this._rfb = null;
          // A preceding securityfailure already reported the precise
          // reason; don't mask it with the generic message.
          if (!authFailed) {
            this.notify(
              clean ? 'info' : 'error',
              clean ? 'Disconnected' : 'Connection lost — is a VNC server running on the host?',
            );
          }
          this.resetVncView();
        });
        rfb.addEventListener('securityfailure', (e) => {
          authFailed = true;
          this.notify('error', 'Authentication failed' + (e.detail?.reason ? `: ${e.detail.reason}` : ''));
        });
        rfb.addEventListener('credentialsrequired', () => {
          this.notify('warn', 'Password required');
          document.getElementById('vnc-password')?.focus();
        });
      } catch (e) {
        this.vnc.connecting = false;
        this.notify('error', 'Could not load VNC client: ' + e.message);
      }
    },
    disconnectVnc() {
      const rfb = this._rfb;
      this._rfb = null;
      if (rfb) {
        try { rfb.disconnect(); } catch { /* already gone */ }
      }
      this.vnc.connected = false;
      this.vnc.connecting = false;
    },
    setVncMode(mode) {
      this.vnc.mode = mode;
    },
    _vncGestureState() {
      if (!this._vg) {
        this._vg = { pointers: new Map(), ignored: new Set(), scale: 1, tx: 0, ty: 0, pinch: null, pan: null, lastTap: null };
      }
      return this._vg;
    },
    _applyVncTransform() {
      const g = this._vg;
      const el = document.getElementById('vnc-transform');
      if (el && g) el.style.transform = `translate(${g.tx}px, ${g.ty}px) scale(${g.scale})`;
      // noVNC maps pointer coordinates via clientToElement (visual pixels,
      // i.e. including our CSS transform) divided by Display._scale. Sync
      // _scale with the transform so taps land where the finger pointed:
      // _scale = fitScale * zoom, with fitScale computed fresh from the
      // framebuffer/screen sizes (capturing display.scale at connect time
      // is unreliable: noVNC may not have autoscaled yet).
      // (Private field, but the client is vendored at a pinned version.)
      const disp = this._rfb?._display;
      const screen = document.getElementById('vnc-screen');
      if (disp && g && screen && disp.width > 0 && disp.height > 0) {
        const fit = Math.min(screen.clientWidth / disp.width, screen.clientHeight / disp.height);
        disp._scale = fit * g.scale;
      }
    },
    _clampVncTransform() {
      const vp = document.getElementById('vnc-viewport');
      const g = this._vg;
      if (!vp || !g) return;
      const minTx = Math.min(0, vp.clientWidth - vp.clientWidth * g.scale);
      const minTy = Math.min(0, vp.clientHeight - vp.clientHeight * g.scale);
      g.tx = Math.max(minTx, Math.min(0, g.tx));
      g.ty = Math.max(minTy, Math.min(0, g.ty));
    },
    _zoomVncAt(cx, cy, newScale) {
      const g = this._vncGestureState();
      const clamped = Math.max(1, Math.min(4, newScale));
      if (clamped === g.scale) return;
      const ratio = clamped / g.scale;
      g.tx = cx - (cx - g.tx) * ratio;
      g.ty = cy - (cy - g.ty) * ratio;
      g.scale = clamped;
      this._clampVncTransform();
      this._applyVncTransform();
    },
    zoomVnc(factor) {
      const vp = document.getElementById('vnc-viewport');
      if (!vp) return;
      this._zoomVncAt(vp.clientWidth / 2, vp.clientHeight / 2, this._vncGestureState().scale * factor);
    },
    resetVncView() {
      const g = this._vncGestureState();
      g.scale = 1;
      g.tx = 0;
      g.ty = 0;
      g.pinch = null;
      g.pan = null;
      this._applyVncTransform();
    },
    // Two-finger pinch/pan + double-tap (pan mode) over the viewport.
    // Single-finger input normally passes through to noVNC untouched
    // (Cursor mode); in Pan mode a one-finger drag pans instead.
    attachVncGestures() {
      if (this._vncAttached) return;
      this._vncAttached = true;
      const vp = document.getElementById('vnc-viewport');
      if (!vp) return;
      const g = this._vncGestureState();
      const pos = (e) => {
        const r = vp.getBoundingClientRect();
        return { x: e.clientX - r.left, y: e.clientY - r.top };
      };
      const suppress = (e) => { e.preventDefault(); e.stopPropagation(); };

      vp.addEventListener('pointerdown', (e) => {
        const p = pos(e);
        g.pointers.set(e.pointerId, p);
        const now = Date.now();
        if (g.pointers.size === 1 && this.vnc.mode === 'pan' && g.lastTap
            && now - g.lastTap.t < 350
            && Math.hypot(p.x - g.lastTap.x, p.y - g.lastTap.y) < 30) {
          g.ignored.add(e.pointerId);
          if (g.scale > 1.05) this.resetVncView();
          else this._zoomVncAt(p.x, p.y, 2.5);
          suppress(e);
          return;
        }
        if (g.pointers.size === 2) {
          const pts = [...g.pointers.values()];
          g.pinch = {
            d0: Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y) || 1,
            cx: (pts[0].x + pts[1].x) / 2,
            cy: (pts[0].y + pts[1].y) / 2,
            scale: g.scale, tx: g.tx, ty: g.ty,
          };
          suppress(e);
        }
      }, { capture: true });

      vp.addEventListener('pointermove', (e) => {
        if (!g.pointers.has(e.pointerId) && !g.ignored.has(e.pointerId)) return;
        const p = pos(e);
        g.pointers.set(e.pointerId, p);
        if (g.ignored.has(e.pointerId)) { suppress(e); return; }
        if (g.pointers.size >= 2 && g.pinch) {
          const pts = [...g.pointers.values()];
          const d = Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y) || 1;
          const cx = (pts[0].x + pts[1].x) / 2;
          const cy = (pts[0].y + pts[1].y) / 2;
          const ns = Math.max(1, Math.min(4, g.pinch.scale * d / g.pinch.d0));
          const ratio = ns / g.pinch.scale;
          g.scale = ns;
          g.tx = cx - (g.pinch.cx - g.pinch.tx) * ratio;
          g.ty = cy - (g.pinch.cy - g.pinch.ty) * ratio;
          this._clampVncTransform();
          this._applyVncTransform();
          suppress(e);
        } else if (g.pointers.size === 1 && this.vnc.mode === 'pan') {
          if (!g.pan) g.pan = { x: p.x, y: p.y, moved: false };
          const dx = p.x - g.pan.x;
          const dy = p.y - g.pan.y;
          if (!g.pan.moved && Math.hypot(dx, dy) > 6) g.pan.moved = true;
          if (g.pan.moved) {
            g.tx += dx;
            g.ty += dy;
            this._clampVncTransform();
            this._applyVncTransform();
            suppress(e);
          }
          g.pan.x = p.x;
          g.pan.y = p.y;
        }
      }, { capture: true, passive: false });

      const release = (e) => {
        const wasPinch = g.pointers.size >= 2;
        const wasIgnored = g.ignored.delete(e.pointerId);
        g.pointers.delete(e.pointerId);
        if (g.pointers.size < 2) g.pinch = null;
        if (g.pointers.size === 0) {
          if (!wasIgnored && this.vnc.mode === 'pan' && g.pan && !g.pan.moved) {
            g.lastTap = { ...pos(e), t: Date.now() };
          }
          g.pan = null;
        }
        // Let a pinch-ending lift reach noVNC so its mouse-up is not lost;
        // only fully ignored (double-tap) pointers are swallowed.
        if (wasIgnored) suppress(e);
        else if (wasPinch && g.pointers.size >= 1) suppress(e);
      };
      vp.addEventListener('pointerup', release, { capture: true });
      vp.addEventListener('pointercancel', release, { capture: true });

      // Keep noVNC's own touch gesture handling out of pinch/pan moves:
      // it listens for touch events on the canvas, pointer events alone
      // do not stop those.
      const touchBlock = (e) => {
        if (g.pointers.size >= 2 || g.ignored.size > 0
            || (this.vnc.mode === 'pan' && g.pan?.moved)) {
          suppress(e);
        }
      };
      vp.addEventListener('touchstart', touchBlock, { capture: true, passive: false });
      vp.addEventListener('touchmove', touchBlock, { capture: true, passive: false });

      // Orientation/resize changes make noVNC recompute its fit scale;
      // drop our zoom and recapture so _scale stays synced with the
      // transform (registered after noVNC's own resize handler).
      window.addEventListener('resize', () => {
        if (this._rfb) {
          this.resetVncView();
        }
      });

      // Desktop-browser convenience: Ctrl+wheel zooms at the cursor.
      vp.addEventListener('wheel', (e) => {
        if (!e.ctrlKey) return;
        e.preventDefault();
        const p = pos(e);
        this._zoomVncAt(p.x, p.y, g.scale * (e.deltaY < 0 ? 1.15 : 1 / 1.15));
      }, { passive: false });
    },

    // ---- live events ------------------------------------------------------
    async reloadCatalogs() {
      try {
        await Promise.all([this.loadRigs(), this.loadSessions(), this.loadScenes()]);
        if (this.gig.scene) {
          const fresh = this.scenes.find(s => s.id === this.gig.scene.id);
          if (fresh) this.gig.scene = fresh;
        }
      } catch (e) {
        this.notify('error', e.message);
      }
    },
    connectEvents() {
      if (this.ws) return;
      const proto = location.protocol === 'https:' ? 'wss://' : 'ws://';
      const ws = new WebSocket(proto + location.host + '/api/v1/events');
      this.ws = ws;
      ws.onopen = () => { this.connected = true; };
      ws.onmessage = (e) => {
        let msg;
        try { msg = JSON.parse(e.data); } catch { return; }
        if (msg.type === 'status.changed') {
          this.applyStatus(msg.data);
          this.reloadCatalogs();
          this.loadLoaded().catch(err => this.notify('error', err.message));
        } else if (msg.type === 'defaults.changed') {
          this.defaults = { audio_output: msg.data.audio_output || '' };
        } else if (msg.type === 'meters') {
          this.meters = msg.data || {};
        } else if (msg.type === 'backing.changed') {
          this.backing.status = { ...this.backing.status, ...msg.data };
          if (msg.data?.state !== 'Playing') this.backing.seekPos = null;
        } else if (msg.type === 'transport.changed') {
          this.transport.status = { ...this.transport.status, ...msg.data };
        } else if (msg.type === 'plugin.changed') {
          const current = this.loaded.find(x => x.id === msg.data?.id);
          if (current) Object.assign(current, msg.data);
        } else if (msg.type === 'plugin.loaded' || msg.type === 'plugin.unloaded') {
          const id = msg.data?.id;
          if (msg.type === 'plugin.unloaded' && id != null) {
            delete this.meters[id];
            if (this.presetModal.plugin?.id === id) this.closePresets();
            if (this.audioModal.plugin?.id === id) this.closeAudioModal();
            if (this.midiModal.plugin?.id === id) this.closeMidiModal();
          }
          this.loadLoaded().catch(err => this.notify('error', err.message));
        }
      };
      ws.onclose = () => {
        this.connected = false;
        this.ws = null;
        if (!this.needsPairing) setTimeout(() => this.connectEvents(), 3000);
      };
    },
  };
}
