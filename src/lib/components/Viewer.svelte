<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { fetchTitle, imageUrl, renameWork, setSource, workTitle, type Work } from "$lib/library";

  let {
    work,
    hasPrev,
    hasNext,
    onmove,
    onclose,
    onchange,
  }: {
    work: Work;
    hasPrev: boolean;
    hasNext: boolean;
    onmove: (step: 1 | -1) => void;
    onclose: () => void;
    onchange: (workId?: string) => Promise<void>;
  } = $props();

  const MAX_ZOOM = 16;

  let dialog: HTMLDialogElement;
  let stage: HTMLDivElement;
  let img = $state<HTMLImageElement>();

  let page = $state(0);
  let zoom = $state(1);
  let offset = $state({ x: 0, y: 0 });
  let dragging = $state(false);

  let title = $state("");
  let editingTitle = $state(false);
  let url = $state("");
  let saving = $state(false);
  let fetching = $state(false);
  let error = $state("");

  let image = $derived(work.images[Math.min(page, work.images.length - 1)]);
  let canPrev = $derived(page > 0 || hasPrev);
  let canNext = $derived(page < work.images.length - 1 || hasNext);

  $effect(() => dialog.showModal());

  let workId = $derived(work.id);
  $effect(() => {
    workId;
    page = 0;
    error = "";
  });

  // 一覧の再読み込みだけでは、入力中のURLや拡大の状態を変えない
  let sourceUrl = $derived(work.source_url ?? "");
  $effect(() => {
    workId;
    url = sourceUrl;
  });

  let hash = $derived(image.hash);
  $effect(() => {
    hash;
    resetView();
  });

  function resetView() {
    zoom = 1;
    offset = { x: 0, y: 0 };
  }

  function move(step: 1 | -1) {
    const next = page + step;
    if (next >= 0 && next < work.images.length) page = next;
    else if (step === 1 ? hasNext : hasPrev) onmove(step);
  }

  function zoomAt(event: MouseEvent, target: number) {
    const next = Math.min(MAX_ZOOM, Math.max(1, target));
    if (next === 1) return resetView();
    const rect = stage.getBoundingClientRect();
    const x = event.clientX - rect.left - rect.width / 2;
    const y = event.clientY - rect.top - rect.height / 2;
    const ratio = next / zoom;
    offset = { x: x - (x - offset.x) * ratio, y: y - (y - offset.y) * ratio };
    zoom = next;
  }

  function onwheel(event: WheelEvent) {
    event.preventDefault();
    zoomAt(event, zoom * Math.exp(-event.deltaY * 0.002));
  }

  function toggleActualSize(event: MouseEvent) {
    if (zoom !== 1 || !img) return resetView();
    const actual = image.width / (img.clientWidth * devicePixelRatio);
    zoomAt(event, Math.max(actual, 2));
  }

  function onpointerdown(event: PointerEvent) {
    if (event.button !== 0 || zoom === 1) return;
    stage.setPointerCapture(event.pointerId);
    dragging = true;
  }

  function onpointermove(event: PointerEvent) {
    if (dragging) {
      offset = { x: offset.x + event.movementX, y: offset.y + event.movementY };
    }
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.target instanceof HTMLInputElement) return;
    if (event.key === "ArrowLeft") move(-1);
    else if (event.key === "ArrowRight") move(1);
    else return;
    event.preventDefault();
  }

  function editTitle() {
    if (fetching) return;
    title = work.title ?? "";
    editingTitle = true;
  }

  async function rename() {
    if (!editingTitle) return;
    editingTitle = false;
    const id = workId;
    if (title.trim() === (work.title ?? "")) return;
    error = "";
    try {
      await renameWork(id, title);
      await onchange();
    } catch (e) {
      if (id === workId) error = String(e);
    }
  }

  function onTitleKeydown(event: KeyboardEvent) {
    // 日本語変換の確定や取り消しのキーは無視する
    if (event.isComposing) return;
    if (event.key === "Enter") rename();
    else if (event.key === "Escape") editingTitle = false;
    else return;
    // Escapeで拡大表示まで閉じないようにする
    event.preventDefault();
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    saving = true;
    error = "";
    try {
      await onchange(await setSource(work.id, url));
    } catch (e) {
      error = String(e);
      return;
    } finally {
      saving = false;
    }
    if (sourceUrl) await loadTitle();
  }

  async function loadTitle() {
    const id = workId;
    fetching = true;
    error = "";
    try {
      await fetchTitle(id);
      await onchange();
    } catch (e) {
      // 取得中に別の作品へ移動していたら表示しない
      if (id === workId) error = String(e);
    } finally {
      fetching = false;
    }
  }
</script>

<!-- 押したボタンが無効になるとフォーカスがdialogの外に移るため、windowで受け取る -->
<svelte:window {onkeydown} />

<dialog bind:this={dialog} {onclose} aria-label={workTitle(work)}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class={["stage", { zoomed: zoom > 1, dragging }]}
    bind:this={stage}
    {onwheel}
    {onpointerdown}
    {onpointermove}
    onpointerup={() => (dragging = false)}
    onpointercancel={() => (dragging = false)}
    ondblclick={toggleActualSize}
  >
    {#key image.hash}
      <img
        bind:this={img}
        src={imageUrl(image.hash)}
        width={image.width}
        height={image.height}
        alt={workTitle(work)}
        draggable="false"
        style:transform="translate({offset.x}px, {offset.y}px) scale({zoom})"
      />
    {/key}
  </div>

  <button type="button" class="nav prev" disabled={!canPrev} onclick={() => move(-1)} aria-label="前へ">‹</button>
  <button type="button" class="nav next" disabled={!canNext} onclick={() => move(1)} aria-label="次へ">›</button>

  <footer>
    <div class="info">
      {#if editingTitle}
        <input
          type="text"
          aria-label="タイトル"
          placeholder={workTitle({ ...work, title: null })}
          bind:value={title}
          onblur={rename}
          onkeydown={onTitleKeydown}
          {@attach (input) => {
            input.focus();
            input.select();
          }}
        />
      {:else}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <strong title="ダブルクリックで編集" ondblclick={editTitle}>{workTitle(work)}</strong>
      {/if}
      <span>
        {#if work.images.length > 1}{page + 1} / {work.images.length}・{/if}{image.width}×{image.height}・{new Date(
          work.added_at,
        ).toLocaleDateString("ja-JP")}に追加
      </span>
    </div>
    <form onsubmit={save}>
      <input type="text" inputmode="url" placeholder="出典のURL" aria-label="出典のURL" bind:value={url} />
      <button type="submit" disabled={saving || fetching || url.trim() === sourceUrl}>保存</button>
      <button
        type="button"
        disabled={!work.source_url}
        onclick={() => openUrl(work.source_url!).catch((e) => (error = String(e)))}
      >
        開く
      </button>
      <button type="button" disabled={saving || fetching || !sourceUrl} onclick={loadTitle}>
        {fetching ? "取得中…" : "タイトルを取得"}
      </button>
    </form>
    <button type="button" onclick={() => dialog.close()}>閉じる</button>
    {#if error}<p role="alert">{error}</p>{/if}
  </footer>
</dialog>

<style lang="scss">
  @use "$lib/styles/variables" as *;
  @use "$lib/styles/mixins" as *;

  dialog {
    width: 100vw;
    max-width: none;
    height: 100vh;
    max-height: none;
    padding: 0;
    color: var(--color-text);
    background: var(--color-bg);
    border: 0;

    &[open] {
      display: flex;
      flex-direction: column;
    }
  }

  .stage {
    display: flex;
    flex: 1;
    align-items: center;
    justify-content: center;
    min-height: 0;
    overflow: hidden;
    touch-action: none;
    user-select: none;

    &.zoomed {
      cursor: grab;
    }

    &.dragging {
      cursor: grabbing;
    }
  }

  img {
    width: auto;
    height: auto;
    max-height: 100%;
  }

  .nav {
    position: absolute;
    top: 50%;
    width: 44px;
    height: 64px;
    padding: 0;
    font-size: 2rem;
    line-height: 1;
    transform: translateY(-50%);

    &:disabled {
      visibility: hidden;
    }
  }

  .prev {
    left: $space-sm;
  }

  .next {
    right: $space-sm;
  }

  footer {
    display: flex;
    flex-wrap: wrap;
    gap: $space-sm $space-md;
    align-items: center;
    padding: $space-sm $space-md;
    background: var(--color-surface);
    border-top: 1px solid var(--color-border);
  }

  .info {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 200px;

    strong {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    input {
      flex: none;
      font-weight: bold;
    }

    span {
      color: var(--color-text-muted);
      font-size: 0.8125rem;
    }
  }

  form {
    display: flex;
    flex: 1;
    gap: $space-sm;
    min-width: 280px;
  }

  input {
    flex: 1;
    min-width: 0;
  }

  p {
    flex-basis: 100%;
    margin: 0;
    color: var(--color-danger);
  }
</style>
