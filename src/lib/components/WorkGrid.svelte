<script lang="ts">
  import { thumbnailUrl, workTitle, type Work } from "$lib/library";

  let { works, onopen }: { works: Work[]; onopen: (work: Work) => void } = $props();
</script>

<ul>
  {#each works as work (work.id)}
    <li data-work-id={work.id}>
      <button type="button" onclick={() => onopen(work)} title={workTitle(work)}>
        <img src={thumbnailUrl(work.images[0].hash)} alt={workTitle(work)} loading="lazy" />
        {#if work.images.length > 1}
          <span class="count" aria-label="{work.images.length}枚">{work.images.length}</span>
        {/if}
      </button>
    </li>
  {/each}
</ul>

<style lang="scss">
  @use "$lib/styles/variables" as *;
  @use "$lib/styles/mixins" as *;

  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
    gap: $space-sm;
    margin: 0;
    padding: $space-md $space-lg;
    list-style: none;

    @include mobile {
      grid-template-columns: repeat(3, 1fr);
      gap: $space-xs;
      padding: $space-xs;
    }
  }

  button {
    position: relative;
    display: block;
    width: 100%;
    aspect-ratio: 1;
    padding: 0;
    overflow: hidden;
    background: var(--color-surface);
    border: 0;
    border-radius: $radius;
    cursor: pointer;

    &:hover img {
      opacity: 0.85;
    }
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .count {
    position: absolute;
    top: $space-xs;
    right: $space-xs;
    padding: 0 $space-sm;
    color: #fff;
    font-size: 0.75rem;
    background: rgb(0 0 0 / 60%);
    border-radius: $radius;
  }
</style>
