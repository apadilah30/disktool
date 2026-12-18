import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { save } from '@tauri-apps/plugin-dialog';
import type { ChildInfo, Crumb, ProgressEvent, ScanSummary, VolumeInfo } from './api';
import { api, itemSize } from './api';
import {
  driveTypeLabel,
  formatBytes,
  formatCount,
  formatDuration,
  formatTime,
  usedPercent,
} from './format';
import { Treemap } from './components/Treemap';
import { CleanupPanel } from './components/CleanupPanel';

type Phase = 'pick' | 'scanning' | 'results';
type TopTab = 'dirs' | 'files';
type ViewTab = 'map' | 'clean';

interface Toast {
  kind: 'info' | 'error';
  text: string;
}

/** Brand mark: disk platter with the used portion filled (see assets/branding/logo-mark.svg). */
function DiskMark() {
  return (
    <svg className="brand-mark" viewBox="0 0 48 48" aria-hidden="true">
      <circle cx="24" cy="24" r="18.6" fill="none" stroke="#22d3ee" strokeWidth="2.2" />
      <circle cx="24" cy="24" r="14.8" fill="#1b2f55" />
      <path d="M24 24 L24 9.2 A14.8 14.8 0 1 1 11.18 31.4 Z" fill="#22d3ee" />
      <circle cx="24" cy="24" r="6.9" fill="#0b1220" stroke="#22375c" strokeWidth="0.8" />
      <circle cx="24" cy="24" r="2.3" fill="#67e8f9" />
    </svg>
  );
}

export default function App() {
  const [phase, setPhase] = useState<Phase>('pick');
  const [volumes, setVolumes] = useState<VolumeInfo[]>([]);
  const [selectedMount, setSelectedMount] = useState('');
  const [customPath, setCustomPath] = useState('');
  const [scanRoot, setScanRoot] = useState('');
  const [progress, setProgress] = useState<ProgressEvent | null>(null);
  const [summary, setSummary] = useState<ScanSummary | null>(null);
  const [crumbs, setCrumbs] = useState<Crumb[]>([]);
  const [cells, setCells] = useState<ChildInfo[]>([]);
  const [totalChildren, setTotalChildren] = useState(0);
  const [topDirs, setTopDirs] = useState<ChildInfo[]>([]);
  const [topFiles, setTopFiles] = useState<ChildInfo[]>([]);
  const [topTab, setTopTab] = useState<TopTab>('dirs');
  const [view, setView] = useState<ViewTab>('map');
  const [selected, setSelected] = useState<{ item: ChildInfo; path: string } | null>(null);
  const [toast, setToast] = useState<Toast | null>(null);
  const [busy, setBusy] = useState(false);
  const toastTimer = useRef<number | undefined>(undefined);

  const showToast = useCallback((kind: Toast['kind'], text: string) => {
    setToast({ kind, text });
    if (toastTimer.current) window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), 5000);
  }, []);

  const refreshVolumes = useCallback(async () => {
    try {
      const list = await api.listVolumes();
      setVolumes(list);
      setSelectedMount((prev) => prev || list.find((v) => v.ready)?.mount_point || '');
    } catch (err) {
      showToast('error', `Gagal membaca daftar volume: ${String(err)}`);
    }
  }, [showToast]);

  const loadDir = useCallback(
    async (id: number) => {
      try {
        const [page, trail] = await Promise.all([api.getTreemap(id, 1500), api.getBreadcrumb(id)]);
        setCells(page.entries);
        setTotalChildren(page.total);
        setCrumbs(trail);
      } catch (err) {
        showToast('error', `Gagal memuat folder: ${String(err)}`);
      }
    },
    [showToast],
  );

  const onScanDone = useCallback(
    async (next: ScanSummary) => {
      setSummary(next);
      setPhase('results');
      setProgress(null);
      setSelected(null);
      await loadDir(0);
      try {
        const [dirs, files] = await Promise.all([api.getTop('dirs', 80), api.getTop('files', 80)]);
        setTopDirs(dirs);
        setTopFiles(files);
      } catch (err) {
        showToast('error', `Gagal memuat daftar terbesar: ${String(err)}`);
      }
    },
    [loadDir, showToast],
  );

  useEffect(() => {
    void refreshVolumes();
  }, [refreshVolumes]);

  useEffect(() => {
    const progressListen = listen<ProgressEvent>('scan-progress', (event) => {
      setProgress(event.payload);
    });
    const doneListen = listen<ScanSummary>('scan-done', (event) => {
      void onScanDone(event.payload);
    });
    return () => {
      void progressListen.then((unlisten) => unlisten());
      void doneListen.then((unlisten) => unlisten());
    };
  }, [onScanDone]);

  useEffect(() => {
    void (async () => {
      try {
        const existing = await api.getSummary();
        if (existing) await onScanDone(existing);
      } catch {
        // No backend state yet (first launch); stay on the picker.
      }
    })();
  }, [onScanDone]);

  const beginScan = useCallback(
    async (root: string) => {
      const target = root.trim();
      if (!target || busy) return;
      setBusy(true);
      setPhase('scanning');
      setView('map');
      setScanRoot(target);
      setProgress({ files: 0, dirs: 0, bytes: 0, errors: 0 });
      setSummary(null);
      setSelected(null);
      setCells([]);
      setCrumbs([]);
      setTopDirs([]);
      setTopFiles([]);
      setTotalChildren(0);
      try {
        await api.startScan(target);
      } catch (err) {
        showToast('error', String(err));
        setPhase((prev) => (prev === 'scanning' ? 'pick' : prev));
        void refreshVolumes();
      } finally {
        setBusy(false);
      }
    },
    [busy, refreshVolumes, showToast],
  );

  const cancelScan = useCallback(async () => {
    try {
      await api.cancelScan();
      showToast('info', 'Membatalkan pemindaian…');
    } catch (err) {
      showToast('error', String(err));
    }
  }, [showToast]);

  const selectItem = useCallback(
    async (item: ChildInfo) => {
      try {
        const path = await api.getPath(item.id);
        setSelected({ item, path });
      } catch (err) {
        showToast('error', String(err));
      }
    },
    [showToast],
  );

  const navigateTo = useCallback(
    (id: number) => {
      setSelected(null);
      void loadDir(id);
    },
    [loadDir],
  );

  const openDirectory = useCallback(
    (item: ChildInfo) => {
      navigateTo(item.id);
    },
    [navigateTo],
  );

  const reveal = useCallback(
    async (id: number) => {
      try {
        await api.reveal(id);
      } catch (err) {
        showToast('error', `Tidak bisa membuka Explorer: ${String(err)}`);
      }
    },
    [showToast],
  );

  const exportAs = useCallback(
    async (kind: 'csv' | 'json') => {
      try {
        const target = await save({
          defaultPath: kind === 'csv' ? 'disk-scan.csv' : 'disk-scan.json',
          filters: [{ name: kind.toUpperCase(), extensions: [kind] }],
        });
        if (!target) return;
        const written = kind === 'csv' ? await api.exportCsv(target) : await api.exportJson(target);
        showToast('info', `Tersimpan: ${written}`);
      } catch (err) {
        showToast('error', `Gagal mengekspor: ${String(err)}`);
      }
    },
    [showToast],
  );

  const pickTop = useCallback(
    (item: ChildInfo) => {
      if (item.kind === 'dir') openDirectory(item);
      else void selectItem(item);
    },
    [openDirectory, selectItem],
  );

  const topItems = topTab === 'dirs' ? topDirs : topFiles;
  const topMax = topItems.length > 0 ? itemSize(topItems[0]) : 1;

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <DiskMark />
          <div>
            <h1>DiskTool</h1>
            <p>Pemindai &amp; pembersih ruang disk · lokal &amp; offline</p>
          </div>
        </div>
        <div className="actions">
          {phase === 'results' && summary && (
            <>
              <button className="btn ghost" onClick={() => void exportAs('csv')}>
                Ekspor CSV
              </button>
              <button className="btn ghost" onClick={() => void exportAs('json')}>
                Ekspor JSON
              </button>
              <button
                className="btn ghost"
                onClick={() => {
                  setPhase('pick');
                  void refreshVolumes();
                }}
              >
                Volume lain
              </button>
              <button className="btn primary" disabled={busy} onClick={() => void beginScan(summary.rootPath)}>
                Pindai ulang
              </button>
            </>
          )}
        </div>
      </header>

      {phase === 'pick' && (
        <main className="pick">
          <div className="pick-intro">
            <h2>Drive mana yang ingin dipetakan?</h2>
            <p>
              Pilih volume atau arahkan ke folder tertentu. Semua pemindaian berjalan di komputer ini — tidak ada
              data yang dikirim ke mana pun.
            </p>
          </div>

          <div className="volume-grid">
            {volumes.map((volume) => {
              const pct = usedPercent(volume.total_bytes, volume.free_bytes);
              const active = selectedMount === volume.mount_point;
              return (
                <button
                  key={volume.mount_point}
                  type="button"
                  className={`volume-card ${active ? 'selected' : ''} ${!volume.ready ? 'unready' : ''}`}
                  disabled={!volume.ready}
                  onClick={() => setSelectedMount(volume.mount_point)}
                >
                  <div className="volume-head">
                    <span className="mount">{volume.mount_point}</span>
                    <span className="badge">{driveTypeLabel(volume.drive_type)}</span>
                  </div>
                  <div className="volume-label">
                    {volume.label || 'Tanpa label'} · {volume.fs || '?'}
                  </div>
                  {volume.ready ? (
                    <>
                      <div className="bar" aria-hidden="true">
                        <div
                          className={`bar-fill ${pct > 90 ? 'hot' : pct > 75 ? 'warm' : ''}`}
                          style={{ width: `${pct}%` }}
                        />
                      </div>
                      <div className="volume-foot">
                        <span>{formatBytes(volume.free_bytes)} bebas</span>
                        <span>{formatBytes(volume.total_bytes)}</span>
                      </div>
                    </>
                  ) : (
                    <div className="volume-foot unready-note">Tidak siap / tidak ada media</div>
                  )}
                </button>
              );
            })}
            {volumes.length === 0 && <div className="empty-note">Tidak ada volume terdeteksi.</div>}
          </div>

          <div className="pick-actions">
            <button
              className="btn primary big"
              disabled={!selectedMount || busy}
              onClick={() => void beginScan(selectedMount)}
            >
              Pindai {selectedMount || 'volume'}
            </button>
          </div>

          <div className="divider">
            <span>atau folder tertentu</span>
          </div>

          <form
            className="custom-path"
            onSubmit={(event) => {
              event.preventDefault();
              void beginScan(customPath);
            }}
          >
            <input
              type="text"
              value={customPath}
              onChange={(event) => setCustomPath(event.target.value)}
              placeholder="Contoh: C:\Users\Nama\Downloads"
              spellCheck={false}
              autoComplete="off"
            />
            <button className="btn ghost" type="submit" disabled={!customPath.trim() || busy}>
              Pindai folder
            </button>
          </form>

          <p className="fineprint">
            Tidak perlu hak admin. Folder yang tidak bisa dibaca (misalnya System Volume Information) akan dilewati dan
            dihitung sebagai error. Placeholder OneDrive tidak pernah diunduh.
          </p>
        </main>
      )}

      {phase === 'scanning' && (
        <main className="scanning">
          <div className="scan-card">
            <div className="scan-spinner" aria-hidden="true" />
            <h2>Memindai {scanRoot}</h2>
            <p className="scan-sub">Membaca daftar folder secara paralel. Kamu bisa membatalkan kapan saja.</p>
            <div className="scan-bar" aria-hidden="true">
              <div className="scan-bar-fill" />
            </div>
            <div className="scan-stats">
              <div>
                <span>Berkas</span>
                <strong>{formatCount(progress?.files ?? 0)}</strong>
              </div>
              <div>
                <span>Folder</span>
                <strong>{formatCount(progress?.dirs ?? 0)}</strong>
              </div>
              <div>
                <span>Terbaca</span>
                <strong>{formatBytes(progress?.bytes ?? 0)}</strong>
              </div>
              <div>
                <span>Tak terbaca</span>
                <strong>{formatCount(progress?.errors ?? 0)}</strong>
              </div>
            </div>
            <button className="btn ghost" onClick={() => void cancelScan()}>
              Batalkan
            </button>
          </div>
        </main>
      )}

      {phase === 'results' && summary && (
        <main className="results">
          <section className="summary-strip">
            <div className="stat wide">
              <span>Lokasi</span>
              <strong title={summary.rootPath}>{summary.rootPath}</strong>
            </div>
            <div className="stat">
              <span>Berkas</span>
              <strong>{formatCount(summary.files)}</strong>
            </div>
            <div className="stat">
              <span>Folder</span>
              <strong>{formatCount(summary.dirs)}</strong>
            </div>
            <div className="stat">
              <span>Ukuran</span>
              <strong>{formatBytes(summary.bytes)}</strong>
            </div>
            <div className="stat">
              <span>Durasi</span>
              <strong>{formatDuration(summary.durationMs)}</strong>
            </div>
            {summary.errors > 0 && (
              <div className="stat warn" title={summary.errorSamples.join('\n')}>
                <span>Tak terbaca</span>
                <strong>{formatCount(summary.errors)}</strong>
              </div>
            )}
          </section>

          {summary.cancelled && (
            <div className="notice">
              Pemindaian dibatalkan — hasil di bawah hanya mencakup apa yang sempat terbaca.
            </div>
          )}

          <div className="view-switch" role="tablist" aria-label="Tampilan hasil">
            <button
              type="button"
              role="tab"
              aria-selected={view === 'map'}
              className={view === 'map' ? 'active' : ''}
              onClick={() => setView('map')}
            >
              Peta ruang
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={view === 'clean'}
              className={view === 'clean' ? 'active' : ''}
              onClick={() => setView('clean')}
            >
              Pembersihan
            </button>
          </div>

          {view === 'clean' ? (
            <CleanupPanel rootPath={summary.rootPath} onToast={showToast} />
          ) : (
            <>
          <div className="workspace">
            <div className="main-col">
              <nav className="crumbs" aria-label="Lokasi folder">
                {crumbs.map((crumb, index) => (
                  <span className="crumb-wrap" key={crumb.id}>
                    {index > 0 && <span className="crumb-sep">›</span>}
                    <button
                      type="button"
                      className={`crumb ${index === crumbs.length - 1 ? 'current' : ''}`}
                      title={crumb.name}
                      onClick={() => {
                        if (index < crumbs.length - 1) navigateTo(crumb.id);
                      }}
                    >
                      {crumb.name}
                    </button>
                  </span>
                ))}
              </nav>

              <section className="treemap-card">
                <div className="card-head">
                  <span>
                    Peta ruang · {formatCount(totalChildren)} item di folder ini
                    {totalChildren > cells.length && ` (menampilkan ${formatCount(cells.length)} terbesar)`}
                  </span>
                  <span className="hint">Klik folder untuk masuk · klik berkas untuk detail</span>
                </div>
                <Treemap
                  items={cells}
                  selectedId={selected?.item.id ?? null}
                  onOpenDir={openDirectory}
                  onSelect={(item) => void selectItem(item)}
                />
              </section>
            </div>

            <aside className="side-col">
              <section className="panel">
                <div className="tabs" role="tablist">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={topTab === 'dirs'}
                    className={topTab === 'dirs' ? 'active' : ''}
                    onClick={() => setTopTab('dirs')}
                  >
                    Folder terbesar
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={topTab === 'files'}
                    className={topTab === 'files' ? 'active' : ''}
                    onClick={() => setTopTab('files')}
                  >
                    File terbesar
                  </button>
                </div>
                <ul className="toplist">
                  {topItems.map((item) => {
                    const size = itemSize(item);
                    const width = Math.max(2, (size / topMax) * 100);
                    return (
                      <li key={item.id}>
                        <button
                          type="button"
                          className={`toprow ${selected?.item.id === item.id ? 'selected' : ''}`}
                          onClick={() => pickTop(item)}
                          title={`${item.name} — ${formatBytes(size)}`}
                        >
                          <span className="toprow-name">{item.name}</span>
                          <span className="toprow-size">{formatBytes(size)}</span>
                          <span className="toprow-bar" style={{ width: `${width}%` }} />
                        </button>
                      </li>
                    );
                  })}
                  {topItems.length === 0 && <li className="empty-note">Tidak ada data.</li>}
                </ul>
                <p className="panel-foot">Klik folder untuk melompat ke lokasinya.</p>
              </section>
            </aside>
          </div>

          {selected && (
            <section className="detail-bar">
              <div className="detail-main">
                <div className="detail-name">
                  {selected.item.name}
                  {selected.item.recallOnAccess && <span className="tag warn">Cloud placeholder</span>}
                  {selected.item.hidden && <span className="tag">Tersembunyi</span>}
                  {selected.item.system && <span className="tag">Sistem</span>}
                  {selected.item.reparse && <span className="tag">Reparse point</span>}
                  {selected.item.error && <span className="tag danger">Tak terbaca</span>}
                </div>
                <div className="detail-path" title={selected.path}>
                  {selected.path}
                </div>
              </div>
              <div className="detail-stats">
                <div>
                  <span>Ukuran</span>
                  <strong>{formatBytes(itemSize(selected.item))}</strong>
                </div>
                <div>
                  <span>Diubah</span>
                  <strong>{formatTime(selected.item.mtimeUnix)}</strong>
                </div>
              </div>
              <button
                type="button"
                className="btn ghost"
                onClick={() => void reveal(selected.item.id)}
              >
                Tampilkan di Explorer
              </button>
            </section>
          )}
            </>
          )}
        </main>
      )}

      {toast && <div className={`toast ${toast.kind}`}>{toast.text}</div>}
    </div>
  );
}
