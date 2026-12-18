import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ApplyReport, BatchView, CleanupItem, CleanupPlan, DupesReport } from '../api';
import { api, batchStats } from '../api';
import { formatBytes, formatCount, formatTime } from '../format';

interface Props {
  rootPath: string;
  onToast: (kind: 'info' | 'error', text: string) => void;
}

interface RuleGroup {
  ruleId: string;
  ruleName: string;
  items: CleanupItem[];
  bytes: number;
}

/** Rows rendered per rule before collapsing into a "+N lainnya" line (they stay selectable via the group box). */
const MAX_ROWS_PER_RULE = 150;
const DUPES_MIN_SIZE = 1024 * 1024;
const DUPES_TOP = 25;

function stateLabel(state: string): string {
  switch (state) {
    case 'trashed':
      return 'Di bin';
    case 'restored':
      return 'Dipulihkan';
    default:
      return 'Gagal';
  }
}

export function CleanupPanel({ rootPath, onToast }: Props) {
  const [plan, setPlan] = useState<CleanupPlan | null>(null);
  const [planLoading, setPlanLoading] = useState(false);
  const [planError, setPlanError] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [applying, setApplying] = useState(false);
  const [lastReport, setLastReport] = useState<ApplyReport | null>(null);

  const [batches, setBatches] = useState<BatchView[] | null>(null);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [restoringId, setRestoringId] = useState<string | null>(null);

  const [dupes, setDupes] = useState<DupesReport | null>(null);
  const [dupesLoading, setDupesLoading] = useState(false);
  const [dupesError, setDupesError] = useState<string | null>(null);

  const initialized = useRef(false);

  const loadPlan = useCallback(async () => {
    setPlanLoading(true);
    setPlanError(null);
    try {
      const next = await api.getCleanupPlan();
      setPlan(next);
      setSelected((prev) => {
        const valid = new Set(next.items.map((item) => item.entryId));
        if (!initialized.current) {
          // First load for this scan: every proposed item starts checked.
          initialized.current = true;
          return valid;
        }
        const kept = new Set<number>();
        for (const id of prev) if (valid.has(id)) kept.add(id);
        return kept;
      });
    } catch (err) {
      setPlanError(String(err));
    } finally {
      setPlanLoading(false);
    }
  }, []);

  const loadHistory = useCallback(async () => {
    setHistoryLoading(true);
    setHistoryError(null);
    try {
      setBatches(await api.getJournalBatches());
    } catch (err) {
      setHistoryError(String(err));
    } finally {
      setHistoryLoading(false);
    }
  }, []);

  useEffect(() => {
    initialized.current = false;
    setPlan(null);
    setSelected(new Set());
    setLastReport(null);
    setBatches(null);
    setDupes(null);
    setDupesError(null);
    void loadPlan();
    void loadHistory();
  }, [rootPath, loadPlan, loadHistory]);

  useEffect(() => {
    if (!confirming) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !applying) setConfirming(false);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [confirming, applying]);

  const groups = useMemo<RuleGroup[]>(() => {
    if (!plan) return [];
    const map = new Map<string, RuleGroup>();
    const out: RuleGroup[] = [];
    for (const summary of plan.summary) {
      const group: RuleGroup = {
        ruleId: summary.ruleId,
        ruleName: summary.ruleName,
        items: [],
        bytes: 0,
      };
      map.set(summary.ruleId, group);
      out.push(group);
    }
    for (const item of plan.items) {
      let group = map.get(item.ruleId);
      if (!group) {
        group = { ruleId: item.ruleId, ruleName: item.ruleName, items: [], bytes: 0 };
        map.set(item.ruleId, group);
        out.push(group);
      }
      group.items.push(item);
      group.bytes += item.size;
    }
    return out;
  }, [plan]);

  const selectedSummary = useMemo(() => {
    let count = 0;
    let bytes = 0;
    if (plan) {
      for (const item of plan.items) {
        if (selected.has(item.entryId)) {
          count += 1;
          bytes += item.size;
        }
      }
    }
    return { count, bytes };
  }, [plan, selected]);

  const toggleItem = useCallback((id: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const setGroup = useCallback((items: CleanupItem[], on: boolean) => {
    setSelected((prev) => {
      const next = new Set(prev);
      for (const item of items) {
        if (on) next.add(item.entryId);
        else next.delete(item.entryId);
      }
      return next;
    });
  }, []);

  const selectAll = useCallback(() => {
    if (plan) setSelected(new Set(plan.items.map((item) => item.entryId)));
  }, [plan]);

  const clearAll = useCallback(() => setSelected(new Set()), []);

  const confirmApply = useCallback(async () => {
    if (!plan || selectedSummary.count === 0) return;
    const ids = plan.items.filter((item) => selected.has(item.entryId)).map((item) => item.entryId);
    setApplying(true);
    try {
      const report = await api.applyCleanup(ids);
      setLastReport(report);
      if (report.failedCount > 0) {
        onToast(
          'error',
          `${formatCount(report.trashedCount)} item dipindahkan, ${formatCount(report.failedCount)} gagal`,
        );
      } else {
        onToast(
          'info',
          `${formatCount(report.trashedCount)} item (${formatBytes(report.trashedBytes)}) dipindahkan ke Recycle Bin`,
        );
      }
    } catch (err) {
      onToast('error', `Gagal membersihkan: ${String(err)}`);
    } finally {
      setApplying(false);
      setConfirming(false);
      await Promise.all([loadPlan(), loadHistory()]);
    }
  }, [plan, selected, selectedSummary.count, onToast, loadPlan, loadHistory]);

  const restore = useCallback(
    async (batch: BatchView) => {
      setRestoringId(batch.batchId);
      try {
        const report = await api.restoreBatch(batch.batchId);
        if (report.failedCount > 0) {
          onToast(
            'error',
            `${formatCount(report.restoredCount)} item dipulihkan, ${formatCount(report.failedCount)} gagal`,
          );
        } else {
          onToast(
            'info',
            `${formatCount(report.restoredCount)} item (${formatBytes(report.restoredBytes)}) dipulihkan`,
          );
        }
      } catch (err) {
        onToast('error', `Gagal memulihkan: ${String(err)}`);
      } finally {
        setRestoringId(null);
        await Promise.all([loadHistory(), loadPlan()]);
      }
    },
    [onToast, loadHistory, loadPlan],
  );

  const searchDupes = useCallback(async () => {
    setDupesLoading(true);
    setDupesError(null);
    try {
      setDupes(await api.findDuplicates(DUPES_MIN_SIZE, DUPES_TOP));
    } catch (err) {
      setDupesError(String(err));
    } finally {
      setDupesLoading(false);
    }
  }, []);

  const allSelected = plan ? plan.items.length > 0 && selectedSummary.count === plan.items.length : false;

  return (
    <>
      <div className="cleanup">
        <section className="clean-card plan-card" aria-label="Rencana pembersihan">
          <header className="clean-head">
            <div>
              <h2>Rencana pembersihan</h2>
              <p>
                {plan
                  ? `${formatCount(plan.totalItems)} item · ${formatBytes(plan.totalBytes)} bisa dibebaskan`
                  : 'Menyusun rencana…'}
              </p>
            </div>
            <button
              type="button"
              className="btn ghost small"
              disabled={planLoading || applying}
              onClick={() => void loadPlan()}
            >
              {planLoading ? 'Memuat…' : 'Muat ulang'}
            </button>
          </header>

          <div className="clean-body">
            {planError && <div className="clean-error">Gagal memuat rencana: {planError}</div>}

            {planLoading && !plan && <div className="clean-empty">Menyusun rencana dari hasil pemindaian…</div>}

            {plan && plan.items.length === 0 && !planLoading && (
              <div className="clean-empty">
                <strong>Tidak ada yang perlu dibersihkan.</strong>
                <span>Aturan bawaan tidak menemukan berkas sementara, cache, atau log lama di lokasi ini.</span>
              </div>
            )}

            {plan && plan.items.length > 0 && (
              <>
                <div className="clean-toolbar">
                  <label className="check-all">
                    <input
                      type="checkbox"
                      checked={allSelected}
                      ref={(el) => {
                        if (el) el.indeterminate = selectedSummary.count > 0 && !allSelected;
                      }}
                      onChange={(event) => {
                        if (event.target.checked) selectAll();
                        else clearAll();
                      }}
                    />
                    <span>Pilih semua</span>
                  </label>
                  <span className="clean-safety">Dipindahkan ke Recycle Bin, bukan dihapus permanen.</span>
                </div>

                {lastReport && (
                  <div className={`clean-report ${lastReport.failedCount > 0 ? 'warn' : ''}`}>
                    <div>
                      <strong>{formatCount(lastReport.trashedCount)} item</strong> (
                      {formatBytes(lastReport.trashedBytes)}) dipindahkan ke Recycle Bin · batch{' '}
                      <code>{lastReport.batchId}</code>
                      {lastReport.failedCount > 0 && ` · ${formatCount(lastReport.failedCount)} gagal`}
                    </div>
                    {lastReport.failed.map((failure) => (
                      <div key={failure.itemId} className="clean-report-fail">
                        {failure.path}: {failure.error}
                      </div>
                    ))}
                  </div>
                )}

                {groups.map((group) => {
                  const picked = group.items.filter((item) => selected.has(item.entryId)).length;
                  const groupAll = picked === group.items.length && group.items.length > 0;
                  return (
                    <div className="rule-group" key={group.ruleId}>
                      <div className="rule-head">
                        <label className="rule-check">
                          <input
                            type="checkbox"
                            checked={groupAll}
                            ref={(el) => {
                              if (el) el.indeterminate = picked > 0 && !groupAll;
                            }}
                            onChange={(event) => setGroup(group.items, event.target.checked)}
                          />
                          <span className="rule-name">{group.ruleName}</span>
                          <span className="rule-id">{group.ruleId}</span>
                        </label>
                        <span className="rule-total">
                          {formatCount(group.items.length)} item · {formatBytes(group.bytes)}
                        </span>
                      </div>
                      <ul className="rule-items">
                        {group.items.slice(0, MAX_ROWS_PER_RULE).map((item) => (
                          <li key={item.entryId}>
                            <label className="item-row" title={item.path}>
                              <input
                                type="checkbox"
                                checked={selected.has(item.entryId)}
                                onChange={() => toggleItem(item.entryId)}
                              />
                              <span className={`kind-tag ${item.kind}`}>
                                {item.kind === 'dir' ? 'Folder' : 'Berkas'}
                              </span>
                              <span className="item-path">{item.relativePath}</span>
                              {item.fileCount > 1 && (
                                <span className="item-meta">{formatCount(item.fileCount)} berkas</span>
                              )}
                              <span className="item-size">{formatBytes(item.size)}</span>
                            </label>
                          </li>
                        ))}
                        {group.items.length > MAX_ROWS_PER_RULE && (
                          <li className="item-more">
                            + {formatCount(group.items.length - MAX_ROWS_PER_RULE)} item lainnya yang lebih kecil
                            (ikut terpilih lewat kotak grup)
                          </li>
                        )}
                      </ul>
                    </div>
                  );
                })}
              </>
            )}
          </div>

          {plan && plan.items.length > 0 && (
            <footer className="clean-foot">
              <span className="clean-selected">
                <strong>{formatCount(selectedSummary.count)}</strong> dipilih ·{' '}
                {formatBytes(selectedSummary.bytes)}
              </span>
              <button
                type="button"
                className="btn primary"
                disabled={selectedSummary.count === 0 || applying}
                onClick={() => setConfirming(true)}
              >
                Pindahkan ke Recycle Bin
              </button>
            </footer>
          )}
        </section>

        <div className="clean-side">
          <section className="clean-card history-card" aria-label="Riwayat pembersihan">
            <header className="clean-head">
              <div>
                <h2>Riwayat pembersihan</h2>
                <p>Jurnal audit di komputer ini · bisa dipulihkan</p>
              </div>
              <button
                type="button"
                className="btn ghost small"
                disabled={historyLoading || restoringId !== null}
                onClick={() => void loadHistory()}
              >
                {historyLoading ? 'Memuat…' : 'Muat ulang'}
              </button>
            </header>
            <div className="clean-body">
              {historyError && <div className="clean-error">Gagal membaca jurnal: {historyError}</div>}
              {historyLoading && !batches && <div className="clean-empty">Membaca riwayat…</div>}
              {batches && batches.length === 0 && (
                <div className="clean-empty">
                  <strong>Belum ada riwayat.</strong>
                  <span>
                    Setiap batch yang dipindahkan ke Recycle Bin tercatat di sini dan bisa dikembalikan ke lokasi
                    semula.
                  </span>
                </div>
              )}
              {batches?.map((batch) => {
                const stats = batchStats(batch);
                const busy = restoringId === batch.batchId;
                return (
                  <article className="batch" key={batch.batchId} title={batch.rootPath}>
                    <div className="batch-head">
                      <div className="batch-title">
                        <strong>{batch.batchId}</strong>
                        <span>{formatTime(batch.startedAtUnix)}</span>
                      </div>
                      <button
                        type="button"
                        className="btn ghost small"
                        disabled={stats.trashedCount === 0 || restoringId !== null}
                        onClick={() => void restore(batch)}
                      >
                        {busy ? 'Memulihkan…' : 'Pulihkan'}
                      </button>
                    </div>
                    <div className="batch-meta">
                      <span>
                        {formatCount(stats.trashedCount)} di Recycle Bin ({formatBytes(stats.trashedBytes)})
                      </span>
                      {stats.restoredCount > 0 && (
                        <span>{formatCount(stats.restoredCount)} dipulihkan</span>
                      )}
                      {stats.failedCount > 0 && (
                        <span className="warn-text">{formatCount(stats.failedCount)} gagal</span>
                      )}
                    </div>
                    <ul className="batch-items">
                      {batch.items.map((item) => (
                        <li key={item.itemId} title={item.originalPath}>
                          <span className={`state-tag ${item.state}`}>{stateLabel(item.state)}</span>
                          <span className="batch-item-path">{item.originalPath}</span>
                          <span className="batch-item-size">{formatBytes(item.size)}</span>
                          {item.error && <span className="batch-item-error">{item.error}</span>}
                        </li>
                      ))}
                    </ul>
                  </article>
                );
              })}
            </div>
          </section>

          <section className="clean-card dupes-card" aria-label="Berkas duplikat">
            <header className="clean-head">
              <div>
                <h2>Berkas duplikat</h2>
                <p>Isi identik (BLAKE3), ukuran ≥ 1 MiB</p>
              </div>
              <button
                type="button"
                className="btn ghost small"
                disabled={dupesLoading}
                onClick={() => void searchDupes()}
              >
                {dupesLoading ? 'Menghitung…' : dupes ? 'Cari ulang' : 'Cari duplikat'}
              </button>
            </header>
            <div className="clean-body">
              {dupesError && <div className="clean-error">Gagal mencari duplikat: {dupesError}</div>}
              {!dupes && !dupesLoading && !dupesError && (
                <div className="clean-empty">
                  <strong>Belum dicari.</strong>
                  <span>
                    Pencarian membaca isi berkas untuk memastikan salinannya benar-benar sama. Tidak ada yang
                    dihapus otomatis.
                  </span>
                </div>
              )}
              {dupesLoading && <div className="clean-empty">Membaca dan meng-hash berkas…</div>}
              {dupes && !dupesLoading && (
                <>
                  <div className="dupes-summary">
                    <strong>{formatCount(dupes.totalGroups)} grup</strong> · {formatCount(dupes.totalFiles)}{' '}
                    berkas · <span className="dupes-waste">{formatBytes(dupes.totalWastedBytes)}</span> bisa
                    dihemat
                  </div>
                  {dupes.errors > 0 && (
                    <div className="dupes-errors">
                      {formatCount(dupes.errors)} berkas dilewati (berubah atau tak terbaca).
                    </div>
                  )}
                  {dupes.groups.length === 0 && (
                    <div className="clean-empty">
                      <strong>Tidak ada duplikat.</strong>
                      <span>Tidak ditemukan berkas ≥ 1 MiB dengan isi yang sama.</span>
                    </div>
                  )}
                  {dupes.groups.map((group, index) => (
                    <div className="dupe-group" key={`${group.hash}-${index}`}>
                      <div className="dupe-head">
                        <strong>
                          {group.files.length} salinan × {formatBytes(group.size)}
                        </strong>
                        <span>{formatBytes(group.wastedBytes)} bisa dihemat</span>
                      </div>
                      <ul className="dupe-files">
                        {group.files.map((file, fileIndex) => (
                          <li key={file.entryId} title={file.path}>
                            <span className={`state-tag ${fileIndex === 0 ? 'keep' : 'dup'}`}>
                              {fileIndex === 0 ? 'Simpan' : 'Duplikat'}
                            </span>
                            <span className="dupe-path">{file.path}</span>
                          </li>
                        ))}
                      </ul>
                    </div>
                  ))}
                  {dupes.truncated && (
                    <div className="item-more">
                      Menampilkan {dupes.groups.length} dari {dupes.totalGroups} grup teratas.
                    </div>
                  )}
                </>
              )}
            </div>
          </section>
        </div>
      </div>

      {confirming && plan && (
        <div
          className="modal-backdrop"
          role="presentation"
          onClick={() => {
            if (!applying) setConfirming(false);
          }}
        >
          <div
            className="modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="cleanup-confirm-title"
            onClick={(event) => event.stopPropagation()}
          >
            <h2 id="cleanup-confirm-title">Pindahkan ke Recycle Bin?</h2>
            <p>
              <strong>{formatCount(selectedSummary.count)} item</strong> (
              {formatBytes(selectedSummary.bytes)}) akan dipindahkan ke Recycle Bin Windows.
            </p>
            <ul className="modal-rules">
              {groups.map((group) => {
                const count = group.items.filter((item) => selected.has(item.entryId)).length;
                if (count === 0) return null;
                return (
                  <li key={group.ruleId}>
                    <span>{group.ruleName}</span>
                    <span>{formatCount(count)} item</span>
                  </li>
                );
              })}
            </ul>
            <p className="modal-note">
              Tidak ada yang dihapus permanen. Kamu bisa memulihkannya kapan saja lewat panel Riwayat
              pembersihan atau dari Recycle Bin Windows.
            </p>
            <div className="modal-actions">
              <button
                type="button"
                className="btn ghost"
                disabled={applying}
                autoFocus
                onClick={() => setConfirming(false)}
              >
                Batal
              </button>
              <button
                type="button"
                className="btn primary"
                disabled={applying}
                onClick={() => void confirmApply()}
              >
                {applying ? 'Memindahkan…' : 'Ya, pindahkan'}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
