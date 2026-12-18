import type { Column } from "$lib/types";
import { formatMemorySize } from "$lib/utils";

export let column_definitions: Column[] = [
  { id: "name", label: "Имя процесса", visible: true, required: true },
  { id: "pid", label: "PID", visible: true, required: false },
  {
    id: "status",
    label: "Статус",
    visible: true,
  },
  { id: "user", label: "Пользователь", visible: true },
  {
    id: "cpu_usage",
    label: "CPU %",
    visible: true,
    format: (v) => v.toFixed(1) + "%",
  },
  {
    id: "gpu_usage",
    label: "GPU %",
    visible: false,
    format: (v) => (v == null ? "—" : `${v.toFixed(1)}%`),
  },
  {
    id: "memory_usage",
    label: "ОЗУ",
    visible: true,
    format: (v) => (v / (1024 * 1024)).toFixed(1) + " МБ",
  },
  {
    id: "virtual_memory",
    label: "Виртуальная",
    visible: true,
    format: (v) => formatMemorySize(v),
  },
  {
    id: "disk_usage",
    label: "Диск (чт/зап)",
    visible: true,
    format: (v) => {
      const readMB = (v[0] / (1024 * 1024)).toFixed(1);
      const writeMB = (v[1] / (1024 * 1024)).toFixed(1);
      return `${readMB}/${writeMB} МБ`;
    },
  },
  { id: "ppid", label: "Родительский PID", visible: false },
  { id: "root", label: "Корень", visible: false },
  { id: "command", label: "Команда", visible: false },
  { id: "environ", label: "Переменные окружения", visible: false },
  { id: "session_id", label: "ID сессии", visible: false },
  {
    id: "start_time",
    label: "Время запуска",
    visible: false,
    format: (v) => new Date(v * 1000).toLocaleString(), // v is the time where the process was started (in seconds) from epoch
  },
  {
    id: "run_time",
    label: "Время работы",
    visible: true,
    format: (v) => {
      const seconds = v; // v is the time the process has been running in seconds
      const hours = Math.floor(seconds / 3600);
      const minutes = Math.floor((seconds % 3600) / 60);
      const remainingSeconds = seconds % 60;
      return `${hours} ч ${minutes} мин ${remainingSeconds} с`; // Format as HH:MM:SS
    },
  },
];
