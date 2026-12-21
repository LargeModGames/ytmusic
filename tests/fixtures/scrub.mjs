// Makes a small fixture from a raw API answer: the structure stays, and all names,
// ids, tokens, pictures and addresses become invented ones.
// Usage: node scrub.mjs <answer.json> <fixture.json> [rows per list, default 3]
import fs from 'node:fs';
const [,, src, out, keepArg] = process.argv; const KEEP = +(keepArg || 3);
const file = src; const j = JSON.parse(fs.readFileSync(file));
const DROP = /^(trackingParams|clickTrackingParams|loggingContext|loggingDirectives|accessibility.*|.*AccessibilityData|commandMetadata|frameworkUpdates|maxAgeStoreSeconds|microformat|background|serializedShareEntity|ripple.*|.*Color|gradientLayerColors|icon.*Gradient.*|playlistEditableAccess|queueContextParams|queueInsertBehavior|playerParams|webCommandMetadata|storeAsPlaylist|shelfId|targetId|onScrollEntity.*|adSlotLoggingData|multiSelectCheckbox|shareEntityEndpoint|bottomSheetEntityKey|commandEntityKey|voteSortValue)$/;
const maps = {}; const pick = (kind, v, f) => { const m = maps[kind] ??= new Map(); if (!m.has(v)) m.set(v, f(m.size + 1)); return m.get(v) };
const pad = (n, w) => String(n).padStart(w, '0');
const id = v => { let p;
  if ((p = /^(MPTC|MPED)?([A-Za-z0-9_-]{11})$/.exec(v))) return (p[1] || '') + pick('video', p[2], n => 'video-' + pad(n, 5));
  if ((p = /^(MPLA)?(UC)([A-Za-z0-9_-]{22})$/.exec(v))) return (p[1] || '') + pick('channel', p[3], n => 'UCchannel-' + pad(n, 14));
  if ((p = /^(MPREb_|MPLYt_|MPTRt_|MPAD|MPSP)(.+)$/.exec(v))) return p[1] + pick(p[1], p[2], n => 'item-' + pad(n, 6));
  if ((p = /^(VL)?(RDAMVM|RDAMPL|RDEM|RDAO|RDAT|RDMM|RDCLAK5uy_|RDTMAK5uy_|RDPN|OLAK5uy_|PL)(.+)$/.exec(v))) return (p[1] || '') + p[2] + (/^RDAMVM$/.test(p[2]) ? id(p[3]) : pick('list', p[3], n => 'list-' + pad(n, 8)));
  // Service pages, the liked songs, the saved episodes and the feature flags of the service.
  if (/^(FE[a-z_]+|FEmusic_[a-z_]*?|(VL)?(LM|SE)|[A-Z]+(_[A-Z]+)*)$/.test(v)) return v;
  return pick('id', v, n => 'id-' + pad(n, 6)) };
const FIXED = new Set(('Song Video Album Single EP Artist Playlist Podcast Episode Profile Station Songs Videos Albums Artists Playlists Podcasts Episodes Profiles Featured Community More Top Lyrics Related Up next About Comments ' +
 '').split(' '));
const TITLES = /^(Top result|Top songs|Singles & EPs|Live performances|Fans might also like|Community playlists|Featured playlists|Featured on|Quick picks|Up next|Other versions|Releases for you|Moods & moments|Genres|New albums & singles|New music videos|Music videos|Trending|Top music videos|Top artists|Moods & genres|You might also like|Recommended playlists|Similar artists|Other performances|MORE FROM|Latest episodes|From your library|Clear filters|About these results|See all|More|Shuffle play|Start radio|Play next|Add to queue|Save to playlist|Save to library|Remove from library|Go to album|Go to artist|Share|View song credits|Save .*|Sign in|Play all|Shuffle|Radio|Mix|Subscribe|YT Music|Library|Uploads|Popular|All|Discover|Deep cuts|Familiar|Global|United States)$/;
const text = v => { const t = v.trim();
  if (!t || /^[•·,&|]+$/.test(t) || t === 'and' || FIXED.has(t) || TITLES.test(t)) return v;
  if (/^(\d+:)?\d+:\d\d$/.test(t) || /^\d{1,4}$/.test(t)) return v;
  if (/^[\d.,]+[KMB]? (plays|views|songs?|tracks?|subscribers|monthly audience|monthly listeners|minutes?|hours?|items?|videos?)/.test(t) || /^\d+\+? (hours?|minutes?|songs?|tracks?)/.test(t)) return v;
  return pick('text', v, n => 'Text ' + n) };
const url = v => { const s = /=w\d+-h\d+[^?]*$/.exec(v)?.[0]; const k = v.replace(/[=?].*$/, ''); if (/googleusercontent|ggpht|gstatic/.test(v)) return pick('pic', k, n => 'https://lh3.googleusercontent.com/cover-' + n) + (s || ''); if (/ytimg/.test(v)) return pick('pic', k, n => 'https://i.ytimg.com/vi/video-' + pad(n, 5) + '/sddefault.jpg'); return pick('url', v, n => 'https://example.com/' + n) };
// Menu entries that no parser reads.
const NOISE = /queueAddEndpoint|modalEndpoint|shareEntityEndpoint|"signInEndpoint"/;
const walk = (o, key) => {
  if (Array.isArray(o)) { let list = o.filter(x => !(x && (x.menuServiceItemRenderer || x.toggleMenuServiceItemRenderer || x.menuNavigationItemRenderer) && NOISE.test(JSON.stringify(x)))); const max = key === 'runs' ? 99 : key === 'thumbnails' || key === 'sources' ? 2 : key === 'timedLyricsData' ? 4 : /^(contents|items|chips|options)$/.test(key) ? KEEP : 99;
    if (list.length > max) { const kinds = new Map(); const kept = []; for (const x of list) { const k = x && typeof x === 'object' ? Object.keys(x).join() : ''; const n = kinds.get(k) || 0; if (n < max || (x && x.continuationItemRenderer)) kept.push(x); kinds.set(k, n + 1) } list = kept }
    return list.map(x => walk(x, key)) }
  if (o && typeof o === 'object') { const r = {}; for (const [k, v] of Object.entries(o)) { if (DROP.test(k)) continue; if (k === 'responseContext') { r[k] = { visitorData: 'visitor-data' }; continue } r[k] = walk(v, k) } return r }
  if (typeof o !== 'string') return o;
  if (/^(text|simpleText|content|label|title|lyricLine|sourceMessage)$/.test(key)) return text(o);
  if (/^(continuation|token|params|feedbackToken|videoPlaybackPositionFeedbackToken|formEntityKey|formItemEntityKey|opaqueToken|entityId)$/.test(key)) return pick('token', o, n => key + '-' + n);
  if (/^https?:|^\/\//.test(o)) return url(o);
  if (/Ids?$|^playlistSetVideoId$|^setVideoId$/.test(key)) { if (/[sS]etVideoId$/.test(key)) return pick('set', o, n => 'SET' + pad(n, 13)); return id(o) }
  if (/^query$/.test(key)) return 'query';
  // Only a constant of the service stays.
  return /^[A-Z]+(_[A-Z0-9]+)+$|^[A-Z]{2,12}$|^(FEmusic_|image\/)[a-z_]+$/.test(o) ? o : pick('token', o, n => key + '-' + n) };
const r = walk(j, ''); fs.writeFileSync(out, JSON.stringify(r, null, 1) + '\n'); console.log(out, (fs.statSync(out).size / 1024).toFixed(1) + ' KB');
