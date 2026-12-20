async function api(path, opts = {}) {
  const res = await fetch(path, {
    headers: { 'Content-Type': 'application/json', ...(opts.headers || {}) },
    ...opts,
  });
  const text = await res.text();
  let body;
  try { body = text ? JSON.parse(text) : null; } catch { body = null; }
  if (!res.ok || !body || body.ok !== true) {
    const msg = body?.error?.message || body?.error || `HTTP ${res.status}`;
    const err = new Error(msg);
    err.status = res.status;
    throw err;
  }
  return body.data;
}

function spaphApp() {
  return {
    loading: false,
    error: '',
    defaultsMsg: '',
    midiInputs: [],
    audioOutputs: [],
    defaults: { midi_input: null, audio_output: null },
    available: [],
    loaded: [],
    q: '',
    favoritesOnly: false,
    needsPairing: false,
    pairCode: '',

    async init() { await this.refreshAll(); },

    async pair() {
      this.loading = true; this.error = '';
      try {
        await api('/api/v1/pair', { method: 'POST', body: JSON.stringify({ code: this.pairCode }) });
        this.needsPairing = false;
        this.pairCode = '';
        await this.refreshAll();
      } catch (e) { this.error = e.message; }
      finally { this.loading = false; }
    },

    async refreshAll() {
      this.loading = true; this.error = '';
      try {
        await Promise.all([this.loadDefaults(), this.loadDevices(), this.loadAvailable(), this.loadLoaded()]);
      } catch (e) {
        if (e.status === 401) { this.needsPairing = true; this.error = ''; }
        else { this.error = e.message; }
      }
      finally { this.loading = false; }
    },

    async loadDevices() {
      const [midi, audio] = await Promise.all([api('/api/v1/midi/inputs'), api('/api/v1/audio/outputs')]);
      this.midiInputs = midi || []; this.audioOutputs = audio || [];
    },
    async loadDefaults() {
      const d = await api('/api/v1/defaults');
      this.defaults = { midi_input: d.midi_input || '', audio_output: d.audio_output || '' };
    },
    async saveDefaults() {
      this.loading = true; this.defaultsMsg = ''; this.error = '';
      try {
        const d = await api('/api/v1/defaults', { method: 'PUT', body: JSON.stringify({
          midi_input: this.defaults.midi_input || null,
          audio_output: this.defaults.audio_output || null,
        })});
        this.defaults = { midi_input: d.midi_input || '', audio_output: d.audio_output || '' };
        this.defaultsMsg = 'Saved';
      } catch (e) { this.error = e.message; }
      finally { this.loading = false; }
    },
    async loadAvailable() {
      this.loading = true; this.error = '';
      try {
        const params = new URLSearchParams();
        if (this.q) params.set('q', this.q);
        if (this.favoritesOnly) params.set('favorite', '1');
        this.available = await api('/api/v1/plugins/available' + (params.toString() ? '?' + params : ''));
      } catch (e) { this.error = e.message; }
      finally { this.loading = false; }
    },
    async loadLoaded() { this.loaded = await api('/api/v1/plugins/loaded'); },
    async toggleFavorite(p) {
      this.loading = true; this.error = '';
      try {
        if (p.favorite) await api('/api/v1/favorites/' + encodeURIComponent(p.plugin_id), { method: 'DELETE' });
        else await api('/api/v1/favorites', { method: 'POST', body: JSON.stringify({ plugin_id: p.plugin_id }) });
        await this.loadAvailable();
      } catch (e) { this.error = e.message; }
      finally { this.loading = false; }
    },
    async loadPlugin(p) {
      this.loading = true; this.error = '';
      try {
        const data = await api('/api/v1/plugins/load', { method: 'POST', body: JSON.stringify({ plugin_id: p.plugin_id }) });
        if (data?.plugin && !data.plugin.audio_armed) {
          this.error = `Loaded ${data.plugin.name}, but not armed. Check defaults/audio.`;
        }
        await this.loadLoaded();
      } catch (e) { this.error = e.message; }
      finally { this.loading = false; }
    },
    async unloadPlugin(p) {
      this.loading = true; this.error = '';
      try {
        await api('/api/v1/plugins/' + encodeURIComponent(p.id), { method: 'DELETE' });
        await this.loadLoaded();
      } catch (e) { this.error = e.message; }
      finally { this.loading = false; }
    },
  };
}
