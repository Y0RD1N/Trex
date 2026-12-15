import type { MouseEventHandler, ReactNode } from "react";
import { ChevronIcon, CloseIcon } from "../Icons";
import "./ComposerMenu.css";

export function composerAnchor(element: HTMLButtonElement) {
  return { element, above: element.closest<HTMLElement>(".chat-composer-wrap") };
}

type HeaderProps = {
  title: string;
  onClose: () => void;
  onBack?: () => void;
  children?: ReactNode;
  /** Los menús de opciones se recorren con flechas y se cierran con Escape. */
  options?: boolean;
  focusClose?: boolean;
};

export function ComposerMenuHeader({ title, children, onBack, onClose, options, focusClose }: HeaderProps) {
  return <header className="composer-menu-heading">
    {onBack && <button type="button" className="icon-btn" aria-label="Volver" onClick={onBack}><ChevronIcon direction="left" size={14} /></button>}
    <h2>{title}</h2>
    {children}
    <button type="button" className="icon-btn" onClick={onClose} aria-label={`Cerrar ${title.toLocaleLowerCase()}`}
      tabIndex={options ? -1 : undefined} data-menu-autofocus={focusClose ? "" : undefined}><CloseIcon size={15} /></button>
  </header>;
}

export function ComposerLink({ icon, label, value, onClick }: {
  icon: ReactNode; label: string; value?: string; onClick: MouseEventHandler<HTMLButtonElement>;
}) {
  return <button type="button" className="context-item composer-link" onClick={onClick}>
    {icon}<span>{label}</span><small>{value}</small><ChevronIcon size={13} />
  </button>;
}
