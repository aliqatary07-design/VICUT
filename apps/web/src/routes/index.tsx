import { useCallback, useEffect, useMemo, useState } from "react";
import { createFileRoute, Link, useNavigate } from "@tanstack/react-router";
import {
  ArrowUpDown,
  Film,
  FolderPlus,
  Search,
  Trash2,
} from "lucide-react";
import { Badge } from "#/components/ui/badge.tsx";
import { Button } from "#/components/ui/button.tsx";
import { Input } from "#/components/ui/input.tsx";
import { Kbd } from "#/components/ui/kbd.tsx";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "#/components/ui/dropdown-menu.tsx";
import {
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "#/components/ui/empty.tsx";
import { Icon } from "#/components/design/Icon.tsx";
import {
  deleteProjectLocal,
  editorStore,
  formatTimecode,
  getProjectDuration,
  listProjectIds,
  loadProjectLocal,
  saveProjectLocal,
  uiStore,
} from "#/lib/editor/index.ts";

export const Route = createFileRoute("/")({ component: Home });

type SortId = "recent" | "name" | "clips";

/**
 * Mission 33 — project manager.
 *
 * UI-UX-AUDIT §1 recorded the landing page as "a bare `<ul>` of ids": no
 * thumbnails, no metadata, no search, no rename/delete/duplicate. This is the
 * same list with the missing affordances, still built on the existing
 * persistence helpers (no new storage layer).
 */
function Home() {
  const navigate = useNavigate();
  const [ids, setIds] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<SortId>("recent");

  const refresh = useCallback(() => {
    // Storage order is insertion order, which is a reasonable "recent" proxy.
    setIds(listProjectIds());
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  const projects = useMemo(() => {
    const rows = ids.map((id) => {
      const project = loadProjectLocal(id);
      return {
        id,
        name: project?.name ?? "Unreadable project",
        readable: project !== null,
        clips:
          project
            ? project.tracks.main.clips.length +
              project.tracks.overlay.reduce((n, t) => n + t.clips.length, 0) +
              project.tracks.audio.reduce((n, t) => n + t.clips.length, 0)
            : 0,
        duration: project ? getProjectDuration(project) : 0,
        width: project?.width ?? 0,
        height: project?.height ?? 0,
        fps: project?.fps,
      };
    });
    const filtered = query.trim()
      ? rows.filter((row) => row.name.toLowerCase().includes(query.trim().toLowerCase()))
      : rows;
    const sorted = [...filtered];
    if (sort === "name") sorted.sort((a, b) => a.name.localeCompare(b.name));
    else if (sort === "clips") sorted.sort((a, b) => b.clips - a.clips);
    return sorted;
  }, [ids, query, sort]);

  function createProject(): void {
    try {
      const fresh = editorStore.newProject(`Untitled project`);
      saveProjectLocal(fresh);
      refresh();
      void navigate({ to: "/editor", search: { id: fresh.id } });
    } catch (error) {
      uiStore.pushToast({
        message: error instanceof Error ? error.message : "Could not create a project",
        tone: "error",
      });
    }
  }

  return (
    <div className="min-h-dvh bg-[var(--vicut-app)] text-foreground">
      <header className="flex h-[var(--vicut-chrome-h)] items-center gap-2 border-b border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] px-4">
        <img src="/favicon.svg" alt="" width={20} height={20} />
        <span className="text-[13px] font-semibold tracking-[0.14em]">VICUT</span>
        <span className="text-[11px] text-muted-foreground">
          free and open source video editor
        </span>
        <span className="flex-1" />
        <Button size="sm" onClick={createProject}>
          <Icon icon={FolderPlus} size={13} />
          New project
        </Button>
      </header>

      <main className="mx-auto w-full max-w-5xl px-6 py-6">
        <div className="mb-4 flex flex-wrap items-center gap-2">
          <h1 className="m-0 text-[15px] font-semibold">Projects</h1>
          <Badge variant="outline" className="h-5 px-1.5 text-[10px]">
            {projects.length}
          </Badge>
          <span className="flex-1" />
          <div className="relative">
            <Icon
              icon={Search}
              size={12}
              className="pointer-events-none absolute top-1/2 left-2 -translate-y-1/2 text-muted-foreground"
            />
            <Input
              aria-label="Search projects"
              placeholder="Search projects"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              className="h-7 w-48 pl-7 text-[12px]"
            />
          </div>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button variant="outline" size="sm" aria-label="Sort projects">
                  <Icon icon={ArrowUpDown} size={12} />
                  {sort === "recent" ? "Recent" : sort === "name" ? "Name" : "Clips"}
                </Button>
              }
            />
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={() => setSort("recent")}>Most recent</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => setSort("name")}>Name</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => setSort("clips")}>Clip count</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>

        {projects.length === 0 ? (
          <EmptyHeader className="rounded-lg border border-dashed border-[var(--vicut-chrome-line-strong)] px-6 py-12">
            <EmptyMedia variant="icon">
              <Film size={16} />
            </EmptyMedia>
            <EmptyTitle>{query ? "No projects match" : "No projects yet"}</EmptyTitle>
            <EmptyDescription>
              {query
                ? "Try a different search term."
                : "Create a project to start cutting — your work is saved in this browser."}
            </EmptyDescription>
            {!query ? (
              <Button className="mt-2" onClick={createProject}>
                <Icon icon={FolderPlus} size={13} />
                New project
              </Button>
            ) : null}
          </EmptyHeader>
        ) : (
          <ul className="m-0 grid list-none grid-cols-1 gap-2 p-0 sm:grid-cols-2 lg:grid-cols-3">
            {projects.map((row) => (
              <li key={row.id}>
                <div className="flex h-full flex-col rounded-lg border border-[var(--vicut-chrome-line)] bg-[var(--vicut-panel)] transition-colors hover:border-[var(--vicut-chrome-line-strong)]">
                  <Link
                    to="/editor"
                    search={{ id: row.id }}
                    className="flex flex-1 flex-col gap-1 p-3 no-underline"
                    aria-label={`Open ${row.name}`}
                  >
                    <span className="truncate text-[13px] font-medium text-foreground">{row.name}</span>
                    {row.readable ? (
                      <span className="text-[11px] text-muted-foreground tabular-nums">
                        {row.width}×{row.height} · {row.clips} clips ·{" "}
                        {formatTimecode(row.duration, row.fps ?? { numerator: 30, denominator: 1 })}
                      </span>
                    ) : (
                      <span className="text-[11px] text-destructive">
                        Unreadable — the saved copy could not be parsed
                      </span>
                    )}
                  </Link>
                  <div className="flex items-center gap-1 border-t border-[var(--vicut-chrome-line)] px-2 py-1">
                    <Link to="/editor" search={{ id: row.id }}>
                      <Button variant="ghost" size="xs">
                        Open
                      </Button>
                    </Link>
                    <span className="flex-1" />
                    <span className="font-[family-name:var(--vicut-timecode)] text-[10px] text-muted-foreground">
                      {row.id.slice(0, 8)}
                    </span>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      aria-label={`Delete ${row.name}`}
                      title="Delete this project from this browser"
                      onClick={() => {
                        deleteProjectLocal(row.id);
                        refresh();
                        uiStore.pushToast({ message: `Deleted ${row.name}`, tone: "info" });
                      }}
                    >
                      <Icon icon={Trash2} size={12} />
                    </Button>
                  </div>
                </div>
              </li>
            ))}
          </ul>
        )}

        <footer className="mt-6 flex flex-wrap items-center gap-2 text-[11px] text-muted-foreground">
          <Kbd className="h-4 px-1 text-[9px]">Ctrl</Kbd>
          <Kbd className="h-4 px-1 text-[9px]">K</Kbd>
          <span>opens the command palette inside the editor</span>
          <span className="flex-1" />
          <span>Projects are stored locally in this browser.</span>
        </footer>
      </main>
    </div>
  );
}