<script lang="ts">
  import { onMount } from "svelte";
  import { isTauri } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { Menu } from "@tauri-apps/api/menu";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import Viewer from "$lib/components/Viewer.svelte";
  import WorkGrid from "$lib/components/WorkGrid.svelte";
  import {
    IMAGE_EXTENSIONS,
    countImages,
    deleteWork,
    filterByTags,
    importClipboard,
    importPaths,
    listWorks,
    summarize,
    unwatchFolder,
    watchFolder,
    watchStatus,
    workTitle,
    type ImportProgress,
    type ImportSummary,
    type WatchStatus,
    type Work,
  } from "$lib/library";

  let works = $state.raw<Work[]>([]);
  let loaded = $state(false);
  let watch = $state<WatchStatus | null>(null);
  let openedId = $state<string | null>(null);
  let dropping = $state(false);
  let importing = $state(false);
  let progress = $state<ImportProgress | null>(null);
  let message = $state("");

  let query = $state("");
  let allTags = $derived([...new Set(works.flatMap((w) => w.tags))].sort((a, b) => a.localeCompare(b, "ja")));

  let filtered = $derived(new Set(filterByTags(works, query)));
  // タグを外して条件に合わなくなっても、拡大表示中の作品は閉じるまで残す
  let shown = $derived(works.filter((w) => filtered.has(w) || w.id === openedId));
  let openedIndex = $derived(shown.findIndex((w) => w.id === openedId));
  let opened = $derived(shown[openedIndex]);

  async function reload() {
    works = await listWorks();
    loaded = true;
  }

  async function attempt(action: () => Promise<void>) {
    try {
      await action();
    } catch (e) {
      message = String(e);
    }
  }

  async function add(run: () => Promise<ImportSummary>) {
    if (importing) {
      message = "取り込みが終わってから、もう一度追加してください";
      return;
    }
    importing = true;
    message = "";
    await attempt(async () => {
      message = summarize(await run());
      await reload();
    });
    importing = false;
    progress = null;
  }

  async function pickImages() {
    const paths = await open({
      multiple: true,
      filters: [{ name: "画像", extensions: IMAGE_EXTENSIONS }],
    });
    if (paths) await add(() => importPaths(paths));
  }

  function onpaste(event: ClipboardEvent) {
    // 拡大表示中は出典URLの入力など、通常の貼り付けのままにする
    if (!isTauri() || opened) return;
    // 検索欄への文字の貼り付け
    if (event.target instanceof HTMLInputElement && event.clipboardData?.types.includes("text/plain")) return;
    event.preventDefault();
    add(importClipboard);
  }

  async function remove(work: Work) {
    const count = work.images.length > 1 ? ` (${work.images.length}枚)` : "";
    const confirmed = await ask(`「${workTitle(work)}」${count}を削除しますか？\n画像ファイルはゴミ箱に移動します。`, {
      title: "画像の削除",
      kind: "warning",
      okLabel: "削除",
      cancelLabel: "キャンセル",
    });
    if (!confirmed) return;
    await deleteWork(work.id);
    message = "";
    await reload();
  }

  const pasteItem = { text: "画像を貼り付け", action: () => add(importClipboard) };
  const deleteItem = {
    text: "削除",
    action: () => {
      const work = menuTarget;
      if (work) attempt(() => remove(work));
    },
  };
  let menu: Promise<Menu> | undefined;
  let workMenu: Promise<Menu> | undefined;
  let menuTarget: Work | undefined;

  function oncontextmenu(event: MouseEvent) {
    if (!isTauri() || opened || event.target instanceof HTMLInputElement) return;
    event.preventDefault();
    const card = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-work-id]") : null;
    menuTarget = works.find((w) => w.id === card?.dataset.workId);
    attempt(async () => {
      if (menuTarget) {
        workMenu ??= Menu.new({ items: [pasteItem, { item: "Separator" }, deleteItem] });
        await (await workMenu).popup();
      } else {
        menu ??= Menu.new({ items: [pasteItem] });
        await (await menu).popup();
      }
    });
  }

  async function pickWatchFolder() {
    const folder = await open({ directory: true });
    if (!folder) return;
    const count = await countImages(folder);
    const importExisting =
      count > 0 &&
      (await ask(`このフォルダには既に${count}枚の画像があります。これらも取り込みますか？`, {
        title: "監視フォルダ",
        okLabel: "取り込む",
        cancelLabel: "今後の画像だけ",
      }));
    await watchFolder(folder, importExisting);
    watch = await watchStatus();
  }

  async function stopWatching() {
    await unwatchFolder();
    watch = null;
  }

  onMount(() => {
    attempt(async () => {
      await reload();
      watch = await watchStatus();
    });
    if (!isTauri()) return;

    const unlisten = [
      listen("library-changed", () => attempt(reload)),
      listen<ImportProgress>("import-progress", (e) => {
        if (importing) progress = e.payload;
      }),
      getCurrentWebview().onDragDropEvent(({ payload }) => {
        if (payload.type === "enter") dropping = payload.paths.length > 0;
        else if (payload.type !== "over") dropping = false;
        if (payload.type === "drop" && payload.paths.length > 0) add(() => importPaths(payload.paths));
      }),
    ];
    return () => unlisten.forEach((p) => p.then((stop) => stop()));
  });
</script>

<svelte:window {onpaste} {oncontextmenu} />

<header class="toolbar">
  <h1>ライブラリ</h1>
  <input type="search" placeholder="タグで絞り込む" aria-label="タグで絞り込む" bind:value={query} />
  <div class="watch">
    {#if watch}
      <span class={{ inactive: !watch.active }} title={watch.path}>
        {watch.active ? "監視中" : "監視できません"}: {watch.path}
      </span>
      <button type="button" onclick={() => attempt(stopWatching)}>解除</button>
    {:else}
      <button type="button" onclick={() => attempt(pickWatchFolder)}>監視フォルダを選ぶ</button>
    {/if}
  </div>
  <button type="button" disabled={importing} onclick={() => attempt(pickImages)}>画像を追加</button>
</header>

<main>
  {#if shown.length > 0}
    <WorkGrid works={shown} onopen={(work) => (openedId = work.id)} />
  {:else if works.length > 0}
    <p class="empty">条件に合う画像がありません</p>
  {:else if loaded}
    <div class="empty">
      <p>まだ画像がありません</p>
      <p>画像やフォルダをここにドロップすると追加できます</p>
      <p>コピーした画像は、右クリックかCtrl+Vで貼り付けられます</p>
    </div>
  {/if}
</main>

{#if opened}
  <Viewer
    work={opened}
    hasPrev={openedIndex > 0}
    hasNext={openedIndex < shown.length - 1}
    {allTags}
    onmove={(step) => (openedId = shown[openedIndex + step].id)}
    onclose={() => (openedId = null)}
    onchange={async (id) => {
      await reload();
      if (id) openedId = id;
    }}
  />
{/if}

{#if dropping}
  <div class="drop">ドロップして追加</div>
{/if}

{#if importing || message}
  <div class="notice" role="status">
    {#if importing}
      取り込み中{#if progress}… {progress.done + 1} / {progress.total}{/if}
    {:else}
      {message}
      <button type="button" onclick={() => (message = "")}>閉じる</button>
    {/if}
  </div>
{/if}

<style lang="scss">
  @use "$lib/styles/variables" as *;
  @use "$lib/styles/mixins" as *;

  .toolbar {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    gap: $space-md;
    align-items: center;
    padding: $space-md $space-lg;
    background: var(--color-surface);
    border-bottom: 1px solid var(--color-border);

    @include mobile {
      padding: $space-sm $space-md;
    }

    h1 {
      margin: 0;
      font-size: 1.125rem;
      white-space: nowrap;
    }

    button {
      flex-shrink: 0;
    }

    input {
      flex: 0 1 280px;
      min-width: 100px;
    }
  }

  .watch {
    display: flex;
    flex: 1;
    gap: $space-sm;
    align-items: center;
    justify-content: flex-end;
    min-width: 0;

    span {
      overflow: hidden;
      color: var(--color-text-muted);
      font-size: 0.8125rem;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .inactive {
      color: var(--color-danger);
    }
  }

  .empty {
    padding: $space-lg;
    color: var(--color-text-muted);
    text-align: center;
  }

  .drop {
    position: fixed;
    inset: $space-sm;
    z-index: 2;
    display: grid;
    place-items: center;
    font-size: 1.25rem;
    background: color-mix(in srgb, var(--color-bg) 85%, transparent);
    border: 2px dashed var(--color-text-muted);
    border-radius: $radius;
    pointer-events: none;
  }

  .notice {
    position: fixed;
    right: $space-md;
    bottom: $space-md;
    z-index: 2;
    display: flex;
    gap: $space-md;
    align-items: center;
    max-width: calc(100vw - 2 * #{$space-md});
    padding: $space-sm $space-md;
    overflow-wrap: anywhere;
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: $radius;
  }
</style>
