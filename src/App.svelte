<script lang="ts">
  import { onMount } from "svelte";
  import Settings from "./lib/Settings/Settings.svelte";
  import Overlay from "./lib/Overlay/Overlay.svelte";
  import UdevWarning from "./lib/Diagnostics/UdevWarning.svelte";
  import SetupWizard from "./lib/Wizard/SetupWizard.svelte";
  import UpdateDialog from "./lib/Update/UpdateDialog.svelte";
  import HistoryWindow from "./lib/History/HistoryWindow.svelte";
  import CommandsWindow from "./lib/Commands/CommandsWindow.svelte";
  import NotesWindow from "./lib/Notes/NotesWindow.svelte";

  // Determine which view to render based on the URL path
  const path = window.location.pathname;

  function getView() {
    if (path.startsWith("/overlay")) return "overlay";
    if (path.startsWith("/udev-warning")) return "udev-warning";
    if (path.startsWith("/wizard")) return "wizard";
    if (path.startsWith("/update")) return "update";
    if (path.startsWith("/history")) return "history";
    if (path.startsWith("/notes")) return "notes";
    if (path.startsWith("/commands")) return "commands";
    return "settings";
  }

  const view = getView();
  if (view === "overlay") {
    document.documentElement.classList.add("overlay-window");
    document.body.classList.add("overlay-window");
  }
</script>

{#if view === "overlay"}
  <Overlay />
{:else if view === "udev-warning"}
  <UdevWarning />
{:else if view === "wizard"}
  <SetupWizard />
{:else if view === "update"}
  <UpdateDialog />
{:else if view === "history"}
  <HistoryWindow />
{:else if view === "notes"}
  <NotesWindow />
{:else if view === "commands"}
  <CommandsWindow />
{:else}
  <Settings />
{/if}
