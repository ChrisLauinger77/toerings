import { saturatedPush } from "./utils"

export const emptyMemory = (): MemData => ({
  mem_total_in_kib: 0,
  mem_used_in_kib: 0,
  use_percent: null
})

export function finiteValue(value: number | null | undefined): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null
}

export function normalizeData(data: Data) {
  // The aggregate is optional and must not occupy a core ring or add to the load.
  const cores = data.cpu
    ?.filter(cpu => cpu.data_type !== "Avg")
    .map(cpu => ({ ...cpu, cpu_usage: finiteValue(cpu.cpu_usage) ?? 0 }))
  return {
    cpu: cores ?? [],
    processes: data.list_of_processes ?? [],
    temperatures: data.temperature_sensors ?? [],
    memory: data.memory ?? emptyMemory(),
    swap: data.swap ?? emptyMemory(),
    disks: data.disks ?? [],
    cpuAvailable: data.cpu !== null,
    memoryAvailable: data.memory !== null,
    swapAvailable: data.swap !== null,
    cpuLoad: cores ? cores.reduce((sum, cpu) => sum + cpu.cpu_usage, 0) / 100 : null,
    memoryPercent: finiteValue(data.memory?.use_percent),
    read:
      data.list_of_processes?.reduce((sum, process) => sum + process.read_bytes_per_sec, 0) ?? null,
    write:
      data.list_of_processes?.reduce((sum, process) => sum + process.write_bytes_per_sec, 0) ??
      null,
    networkPartial: data.network?.partial ?? false,
    rx: data.network?.rx ?? null,
    tx: data.network?.tx ?? null
  }
}

export function updateNetworkData(
  { rx, tx }: { rx: Array<number | null>; tx: Array<number | null> },
  sample: ReturnType<typeof normalizeData>,
  limit: number
) {
  saturatedPush(rx, sample.rx, limit)
  saturatedPush(tx, sample.tx, limit)
  return { rx, tx, partial: sample.networkPartial }
}

export function collectionStatus(data: Data) {
  if (data.failed || data.age_ms > 5000) return "stale"
  if (data.sequence === 0) return "starting"
  const missing = [
    data.cpu,
    data.memory,
    data.swap,
    data.network,
    data.list_of_processes,
    data.disks,
    data.temperature_sensors
  ].some(value => value === null)
  if (missing) return "partial"
  return data.network?.partial ? "networkPartial" : "ready"
}

export function uniqueDisks(disks: DiskData[]): DiskData[] {
  const seen = new Set<string>()
  return [...disks]
    .sort((a, b) => a.mount_point.localeCompare(b.mount_point))
    .filter(disk => {
      // Capacity changes do not change identity. Keep distinct mounts of the same device.
      const identity = JSON.stringify([disk.name, disk.mount_point])
      if (seen.has(identity)) return false
      seen.add(identity)
      return true
    })
}
