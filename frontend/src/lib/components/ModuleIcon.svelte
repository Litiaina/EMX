<script lang="ts">
  import BriefcaseBusiness from '@lucide/svelte/icons/briefcase-business';
  import Building2 from '@lucide/svelte/icons/building-2';
  import CalendarDays from '@lucide/svelte/icons/calendar-days';
  import ClipboardList from '@lucide/svelte/icons/clipboard-list';
  import Database from '@lucide/svelte/icons/database';
  import FileText from '@lucide/svelte/icons/file-text';
  import Folder from '@lucide/svelte/icons/folder';
  import GraduationCap from '@lucide/svelte/icons/graduation-cap';
  import HeartPulse from '@lucide/svelte/icons/heart-pulse';
  import Inbox from '@lucide/svelte/icons/inbox';
  import Landmark from '@lucide/svelte/icons/landmark';
  import Package from '@lucide/svelte/icons/package';
  import Scale from '@lucide/svelte/icons/scale';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import Users from '@lucide/svelte/icons/users';
  import Wrench from '@lucide/svelte/icons/wrench';
  import BadgeCheck from '@lucide/svelte/icons/badge-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import Contact from '@lucide/svelte/icons/contact';
  import Workflow from '@lucide/svelte/icons/workflow';
  import ChartNoAxesColumn from '@lucide/svelte/icons/chart-no-axes-column';
  import Wallet from '@lucide/svelte/icons/wallet';
  import Ticket from '@lucide/svelte/icons/ticket';
  import Truck from '@lucide/svelte/icons/truck';
  import Timer from '@lucide/svelte/icons/timer';
  import { normaliseModuleIcon, type ModuleIconName } from '../util/moduleIcons';

  let { name, size = 16, strokeWidth = 2 }:
    { name?: string | null; size?: number; strokeWidth?: number } = $props();
  const icons = {
    'file-text': FileText,
    'folder': Folder,
    'inbox': Inbox,
    'clipboard-list': ClipboardList,
    'database': Database,
    'users': Users,
    'building-2': Building2,
    'briefcase-business': BriefcaseBusiness,
    'calendar-days': CalendarDays,
    'package': Package,
    'landmark': Landmark,
    'scale': Scale,
    'heart-pulse': HeartPulse,
    'graduation-cap': GraduationCap,
    'shield-check': ShieldCheck,
    'wrench': Wrench,
    'badge-check': BadgeCheck,
    'circle-x': CircleX,
    'contact': Contact,
    'workflow': Workflow,
    'chart-no-axes-column': ChartNoAxesColumn,
    'wallet': Wallet,
    'ticket': Ticket,
    'truck': Truck,
    'timer': Timer
  } satisfies Record<ModuleIconName, typeof FileText>;
  const Icon = $derived(icons[normaliseModuleIcon(name)]);
</script>

<Icon {size} {strokeWidth} />
