import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";

export interface WorkImage {
  hash: string;
  width: number;
  height: number;
}

export interface Work {
  id: string;
  site: string | null;
  source_url: string | null;
  title: string | null;
  note: string | null;
  added_at: number;
  images: WorkImage[];
  tags: string[];
}

export interface ImportSummary {
  added: number;
  duplicates: number;
  failed: { path: string; reason: string }[];
}

export interface ImportProgress {
  done: number;
  total: number;
}

export interface WatchStatus {
  path: string;
  active: boolean;
}

export const IMAGE_EXTENSIONS = ["jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp"];

export const imageUrl = (hash: string) => convertFileSrc(`image-${hash}`, "library");
export const thumbnailUrl = (hash: string) => convertFileSrc(`thumb-${hash}`, "library");

// `pnpm dev` でブラウザから開いたときは空のライブラリとして表示する
export const listWorks = async () => (isTauri() ? invoke<Work[]>("list_works") : []);
export const watchStatus = async () =>
  isTauri() ? invoke<WatchStatus | null>("watch_status") : null;

export const importPaths = (paths: string[]) => invoke<ImportSummary>("import_paths", { paths });
export const importClipboard = () => invoke<ImportSummary>("import_clipboard");
export const setSource = (workId: string, url: string) =>
  invoke<string>("set_source", { workId, url });
export const fetchTitle = (workId: string) => invoke<void>("fetch_title", { workId });
export const renameWork = (workId: string, title: string) =>
  invoke<void>("rename_work", { workId, title });
export const setNote = (workId: string, note: string) =>
  invoke<void>("set_note", { workId, note });
export const deleteWork = (workId: string) => invoke<void>("delete_work", { workId });
export const addTag = (workId: string, name: string) => invoke<void>("add_tag", { workId, name });
export const removeTag = (workId: string, name: string) =>
  invoke<void>("remove_tag", { workId, name });
export const countImages = (folder: string) => invoke<number>("count_images", { folder });
export const watchFolder = (folder: string, importExisting: boolean) =>
  invoke<void>("watch_folder", { folder, importExisting });
export const unwatchFolder = () => invoke<void>("unwatch_folder");

export function workTitle(work: Work): string {
  return work.title ?? work.source_url?.replace(/^https?:\/\/(www\.)?/, "") ?? "無題";
}

const normalize = (text: string) => text.normalize("NFKC").toLowerCase();

/** 空白で区切った語のすべてが、いずれかのタグに含まれる作品だけを返す */
export function filterByTags(works: Work[], query: string): Work[] {
  const terms = normalize(query)
    .split(/\s+/)
    .map((term) => term.replace(/^#+/, ""))
    .filter(Boolean);
  if (terms.length === 0) return works;
  return works.filter((work) => {
    const tags = work.tags.map(normalize);
    return terms.every((term) => tags.some((tag) => tag.includes(term)));
  });
}

export function summarize({ added, duplicates, failed }: ImportSummary): string {
  if (added + duplicates + failed.length === 0) return "対応している画像がありませんでした";
  const parts = [`${added}枚を追加しました`];
  if (duplicates > 0) parts.push(`${duplicates}枚は登録済みです`);
  if (failed.length > 0) {
    const name = failed[0].path.split(/[\\/]/).pop();
    parts.push(`${failed.length}枚は失敗しました (${name}: ${failed[0].reason})`);
  }
  return parts.join("、");
}
