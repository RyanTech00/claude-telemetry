import { useEffect, useState, type ReactNode } from "react";
import { Brand, NavList, Sidebar } from "./Sidebar";
import { Header } from "./Header";
import { IconClose } from "../icons";

interface LayoutProps {
  children: ReactNode;
  title: string;
  activePage: string;
  onNavigate: (page: string) => void;
  alertCount?: number;
}

export function Layout({ children, title, activePage, onNavigate, alertCount }: LayoutProps) {
  // Below the lg breakpoint the sidebar is hidden; before 0.4.0 there was no
  // other way to navigate on a phone or narrow window.
  const [menuOpen, setMenuOpen] = useState(false);

  useEffect(() => {
    if (!menuOpen) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setMenuOpen(false);
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menuOpen]);

  const navigate = (page: string) => {
    setMenuOpen(false);
    onNavigate(page);
  };

  return (
    <div className="app-backdrop flex h-screen overflow-hidden">
      <Sidebar activePage={activePage} onNavigate={navigate} alertCount={alertCount} />

      {menuOpen && (
        <div className="fixed inset-0 z-40 lg:hidden" role="dialog" aria-modal="true" aria-label="Menu">
          <button
            className="absolute inset-0 bg-black/60 backdrop-blur-sm"
            aria-label="Close menu"
            onClick={() => setMenuOpen(false)}
          />
          <div className="absolute inset-y-0 left-0 flex w-72 max-w-[85vw] flex-col border-r border-white/[0.08] bg-slate-950 shadow-2xl animate-slide-in">
            <div className="flex h-16 items-center justify-between border-b border-white/[0.06] px-5">
              <Brand />
              <button
                onClick={() => setMenuOpen(false)}
                aria-label="Close menu"
                className="rounded-lg p-2 text-slate-400 hover:bg-white/[0.05] hover:text-white"
              >
                <IconClose size={18} />
              </button>
            </div>
            <NavList activePage={activePage} onNavigate={navigate} alertCount={alertCount} />
          </div>
        </div>
      )}

      <div className="flex flex-1 flex-col overflow-hidden">
        <Header title={title} onOpenMenu={() => setMenuOpen(true)} />
        <main className="flex-1 overflow-y-auto">
          <div key={activePage} className="mx-auto w-full max-w-[1600px] p-4 animate-fade-in sm:p-6 lg:p-8">
            {children}
          </div>
        </main>
      </div>
    </div>
  );
}
