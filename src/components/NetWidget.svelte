<script lang="ts">
  export let networkData: { rx: Array<number | null>; tx: Array<number | null>; partial?: boolean }
  export let localIp: string | null = null
  export let externalIp: string | null = null
  export let hostname: string | null

  import { calcStrokeWidth, toMetric } from "../lib/utils"
  import { t } from "../lib/i18n"
  import { uPlotAction } from "../lib/actions"
  import { titleColor, accentColor } from "../lib/stores"
  import ArcWidget from "./ArcWidget.svelte"
  import ArcStack from "./ArcStack.svelte"

  $: rx = networkData.rx.at(-1) ?? null
  $: tx = networkData.tx.at(-1) ?? null

  $: attrs = [
    { key: $t("network.hostname"), value: hostname ?? $t("common.notAvailable") },
    { key: $t("network.localIp"), value: localIp ?? $t("common.notAvailable") },
    { key: $t("network.externalIp"), value: externalIp ?? $t("common.notAvailable") }
  ]

  $: arcs = [
    { label: $t("network.down"), value: networkData.rx.at(-1) ?? 0, max: 100 * 1024 ** 2 },
    { label: $t("network.up"), value: networkData.tx.at(-1) ?? 0, max: 100 * 1024 ** 2 }
  ]

  $: inPlotData = {
    x: networkData.rx.map((_, i) => i),
    y: networkData.rx,
    color: $accentColor
  }
  $: outPlotData = {
    x: networkData.tx.map((_, i) => i),
    y: networkData.tx,
    color: $titleColor
  }
</script>

<ArcWidget {attrs}>
  <ArcStack slot="arcStack" {arcs} size={120} strokeWidth={calcStrokeWidth(arcs.length)} />
  <div slot="content">
    <div class="flex">
      <h2>
        {$t("network.title")}
        {#if networkData.partial}
          <span role="img" aria-label={$t("collection.partial")} title={$t("collection.partial")}>
            ⚠
          </span>
        {/if}
      </h2>
      <div class="plot-container">
        <div use:uPlotAction={inPlotData}></div>
        <p class="caption">
          {$t("network.down")}: {rx === null ? $t("common.notAvailable") : `${toMetric(rx)}/s`}
        </p>
        <div use:uPlotAction={outPlotData}></div>
        <p class="caption">
          {$t("network.up")}: {tx === null ? $t("common.notAvailable") : `${toMetric(tx)}/s`}
        </p>
      </div>
    </div>
  </div>
</ArcWidget>

<style>
  .flex {
    display: flex;
  }

  h2 {
    margin: 0;
    font-size: 13px;
    font-weight: 500;
    padding-right: 5px;
    width: 48px;
    text-align: right;
    color: var(--titleColor);
  }

  h2 span {
    display: block;
    color: var(--accentColor);
  }

  .plot-container {
    position: relative;
  }

  .caption {
    text-align: right;
    margin-top: 5px;
  }
</style>
