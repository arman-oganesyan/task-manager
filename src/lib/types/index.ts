// Create a new types file to centralize interfaces
export interface Process {
  pid: number;
  ppid: number;
  name: string;
  cpu_usage: number;
  gpu_usage: number | null;
  memory_usage: number;
  status: string;
  user: string;
  command: string;
  threads?: number;
  environ: string[];
  root: string;
  virtual_memory: number;
  start_time: number;
  run_time: number;
  disk_usage: [number, number]; // [read_bytes, written_bytes]
  session_id?: number;
  /** Local bound ports (TCP LISTEN + UDP). Empty unless a port search is active. */
  ports: number[];
}

export interface ResourceDetailsData {
  identity: {
    cpu_model: string | null;
    physical_cores: number | null;
    architecture: string;
    platform: string;
    os_version: string | null;
    kernel_version: string | null;
  };
  memory_unallocated: number;
  swap_total: number;
  swap_used: number;
  volumes: {
    name: string;
    mount: string;
    file_system: string;
    total: number;
    available: number;
    read_only: boolean;
  }[];
  interfaces: {
    name: string;
    counted: boolean;
    received: number | null;
    sent: number | null;
    received_total: number;
    sent_total: number;
  }[];
}

export interface SystemStats {
  details: ResourceDetailsData;
  cpu_usage: number[];
  memory_total: number;
  memory_used: number;
  memory_free: number;
  memory_cached: number;
  uptime: number;
  load_avg: [number, number, number];
  network_rx_bytes: number | null;
  network_tx_bytes: number | null;
  disk_total_bytes: number;
  disk_used_bytes: number;
  disk_free_bytes: number;
}

/** Volatile resource observations, timed at completion of the existing read. */
export interface ResourceSample {
  timestamp: number;
  interval: number;
  cpu: number | null;
  memory: number | null;
  received: number | null;
  sent: number | null;
  gpus: Record<string, number | null>;
  gpu?: number | null;
  /** CPU cores per process group key. */
  groups?: Record<string, number>;
}

export type ProcessGroupKind = "agent" | "script" | "app" | "system";

export interface ProcessGroup {
  key: string;
  label: string;
  kind: ProcessGroupKind;
  /** Heaviest member, "name (pid)". */
  detail: string;
  /** 1.0 = one fully busy core. */
  cpu_cores: number;
  memory: number;
  processes: number;
}

export interface LimitRule {
  /** Percent of the whole Mac; null = falls back / no limit. */
  cpu_pct: number | null;
  mem_pct: number | null;
  gpu_pct: number | null;
}

export interface LimitsConfig {
  enabled: boolean;
  default: LimitRule;
  groups: Record<string, LimitRule>;
  exceptions: string[];
}

export interface GroupLimitStatus {
  excepted: boolean;
  protected: boolean;
  cpu_limit_cores: number | null;
  mem_limit_bytes: number | null;
  gpu_limit_pct: number | null;
  duty: number;
  throttled: boolean;
  /** Load the limiter may not hold back already exceeds the limit. */
  unreachable: boolean;
  /** The group pauses its own processes; left alone for 10 minutes. */
  self_pausing: boolean;
  mem_over: boolean;
  gpu_over: boolean;
  gpu_pct: number | null;
}

export interface CpuLimits {
  max_cores: number;
  shared_cores: number;
  total_cores: number;
  source: "owner-guard" | "default";
}

export interface ProcessTreeRow {
  process: Process;
  key: string;
  depth: number;
  childCount: number;
  expanded: boolean;
  rootIndex: number;
  familyCpuUsage: number;
  familyMemoryUsage: number;
  familyProcessCount: number;
}

export interface Column {
  id: keyof Process;
  label: string;
  visible: boolean;
  required?: boolean;
  format?: (value: any) => string;
}

export interface Theme {
  name: string;
  label: string;
  colors: {
    base: string;
    mantle: string;
    crust: string;
    text: string;
    subtext0: string;
    subtext1: string;
    surface0: string;
    surface1: string;
    surface2: string;
    overlay0: string;
    overlay1: string;
    blue: string;
    lavender: string;
    sapphire: string;
    sky: string;
    red: string;
    maroon: string;
    peach: string;
    yellow: string;
    green: string;
    teal: string;
  };
}

export interface AppConfig {
  appearance: {
    columnVisibility: Record<string, boolean>;
  };
  behavior: {
    itemsPerPage: number;
    refreshRate: number;
    defaultStatusFilter: string;
    processView?: "flat" | "tree";
    menuBarEnabled: boolean;
    usageAnalytics: boolean;
    keepRunning: boolean;
    language?: "system" | "ru" | "en" | "zh";
  };
}

export interface ColumnDefinition {
  id: string;
  label: string;
  visible: boolean;
  required?: boolean;
}

export interface StatusOption {
  value: string;
  label: string;
}

export interface RefreshRateOption {
  value: number;
  label: string;
}

export interface ToolBarProps {
  searchTerm: string;
  statusFilter: string;
  itemsPerPage: number;
  currentPage: number;
  totalPages: number;
  totalResults: number;
  columns: ColumnDefinition[];
  refreshRate: number;
  isFrozen: boolean;
}

export interface SortConfig {
  field: keyof Process;
  direction: "asc" | "desc";
}

export interface GpuDevice {
  id: string;
  name: string;
  vendor: string;
  utilization: number | null;
  memory_used: number | null;
  memory_total: number | null;
  memory_kind: "shared" | "dedicated" | "unknown";
  temperature: number | null;
  power_watts: number | null;
  core_clock_mhz: number | null;
  cores: number | null;
  source: string;
}
export interface MonitorSnapshot {
  port_error?: string | null;
  frame: {
    captured_at: number;
    sequence: number;
    processes: Process[];
    stats: SystemStats;
    gpus: GpuDevice[];
    groups: ProcessGroup[];
    cpu_limits: CpuLimits;
    limit_status: Record<string, GroupLimitStatus>;
  };
  history: ResourceSample[];
  paused: boolean;
  interval: number;
  error: string | null;
}
export interface OverviewSnapshot {
  captured_at: number;
  stats: SystemStats;
  gpus: GpuDevice[];
  history: ResourceSample[];
  processes: Pick<
    Process,
    | "pid"
    | "start_time"
    | "name"
    | "user"
    | "command"
    | "cpu_usage"
    | "memory_usage"
  >[];
  paused: boolean;
  interval: number;
  error: string | null;
}
