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
    loading: false,
    needsPairing: false,
    pairCode: '',
    connected: false,
    ws: null,
    version: '',
    messages: [],
    messagesOpen: false,
    nextMessageId: 1,
    status: { rig: null, scene: null, session: null, audio_output: null, midi_bindings: [] },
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
    pluginsModal: { open: false, error: '' },
    rigModal: { open: false, name: '', busy: false, error: '' },
    rigLoadModal: { open: false, busy: false, error: '' },
    sessionModal: { open: false, name: '', overwrite: false, busy: false, error: '' },
    audioModal: { open: false, plugin: null, connectTo: '', busy: false, error: '' },
    midiModal: {
      open: false, plugin: null, routes: [], busy: false, error: '',
      form: { bus: '', channel: '', noteMin: '', noteMax: '', filter: 'all', transpose: '' },
    },
    midiChannels: Array.from({ length: 16 }, (_, i) => i + 1),

    async init() {
      const params = new URLSearchParams(location.search);
      const wanted = params.get('tab');
      if (['parameters', 'plugins', 'session', 'scene'].includes(wanted)) this.tab = wanted;
      const wantedView = params.get('view');
      if (['host', 'gig'].includes(wantedView)) this.view = wantedView;
      else if (['host', 'gig'].includes(localStorage.getItem('spaph.view'))) {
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
      this.defaults = { audio_output: d.audio_output || '' };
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
        await Promise.all([this.loadSessions(), this.loadScenes()]);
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
      this.loading = true;
      try {
        const status = await shellApi('/api/v1/sessions/' + encodeURIComponent(s.id) + '/load', { method: 'POST' });
        this.applyStatus(status);
        this.notify('ok', `Session “${s.name}” loaded`);
        await this.loadLoaded();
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
      if (!confirm(`Start scene “${sc.name}”? Its plugins will be preloaded.`)) return;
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
      } catch (e) {
        this.notify('error', e.message);
      } finally {
        this.gig.busy = false;
      }
    },

    // ---- plugins ----------------------------------------------------------
    closeModals(keep) {
      for (const key of ['presetModal', 'pluginsModal', 'rigModal', 'rigLoadModal', 'sessionModal', 'audioModal', 'midiModal']) {
        if (key !== keep) this[key].open = false;
      }
    },
    modalOpen() {
      return [this.presetModal, this.pluginsModal, this.rigModal, this.sessionModal, this.audioModal, this.midiModal]
        .some(m => m.open);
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
      this.pluginsModal = { open: true, error: '' };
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
