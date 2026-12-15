<script lang="ts">
  import { t } from "../lib/i18n"
  import type { collectionStatus } from "../lib/telemetry"

  export let status: ReturnType<typeof collectionStatus>
</script>

{#if status !== "ready"}
  <p class="collection-status" role="status">{$t(`collection.${status}`)}</p>
{/if}

<style>
  .collection-status {
    margin: 0 10px 8px;
    color: var(--accentColor);
  }
</style>
