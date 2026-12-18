import type { Column } from "$lib/types";
import { formatMemorySize } from "$lib/utils";
import { t, locale } from "$lib/i18n";

export let column_definitions: Column[] = [
  { id: "name", label: t("Имя процесса"), visible: true, required: true },
  { id: "pid", label: "PID", visible: true, required: false },
  {
    id: "status",
    label: t("Статус"),
    visible: true,
  },
  { id: "user", label: t("Пользователь"), visible: true },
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
    label: t("ОЗУ"),
    visible: true,
    format: (v) => t("{value} МБ", { value: (v / (1024 * 1024)).toFixed(1) }),
  },
  {
    id: "virtual_memory",
    label: t("Виртуальная"),
    visible: true,
    format: (v) => formatMemorySize(v),
  },
  {
    id: "disk_usage",
    label: t("Диск (чт/зап)"),
    visible: true,
    format: (v) => {
      const readMB = (v[0] / (1024 * 1024)).toFixed(1);
      const writeMB = (v[1] / (1024 * 1024)).toFixed(1);
      return t("{read}/{write} МБ", { read: readMB, write: writeMB });
    },
  },
  { id: "ppid", label: t("Родительский PID"), visible: false },
  { id: "root", label: t("Корень"), visible: false },
  { id: "command", label: t("Команда"), visible: false },
  { id: "environ", label: t("Переменные окружения"), visible: false },
  { id: "session_id", label: t("ID сессии"), visible: false },
  {
    id: "start_time",
    label: t("Время запуска"),
    visible: false,
    format: (v) => new Date(v * 1000).toLocaleString(locale()), // v is the time where the process was started (in seconds) from epoch
  },
  {
    id: "run_time",
    label: t("Время работы"),
    visible: true,
    format: (v) => {
      const seconds = v; // v is the time the process has been running in seconds
      const hours = Math.floor(seconds / 3600);
      const minutes = Math.floor((seconds % 3600) / 60);
      const remainingSeconds = seconds % 60;
      return t("{hours} ч {minutes} мин {seconds} с", {
        hours,
        minutes,
        seconds: remainingSeconds,
      }); // Format as HH:MM:SS
    },
  },
];
