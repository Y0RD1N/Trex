import { useId, useState } from "react";
import { InfoIcon } from "./Icons";

/** Keep the hover hint. A click or keyboard activation pins the explanation
 * inside the row without toggling the enclosing setting. */
export default function SettingInfo({ text }: { text: string }) {
  const [expanded, setExpanded] = useState(false);
  const id = useId();
  return <>
    <span className="setting-info tip" role="button" tabIndex={0} aria-label="Más información"
      aria-expanded={expanded} aria-controls={id} aria-describedby={expanded ? id : undefined}
      data-tip={expanded ? undefined : text}
      onClick={event => { event.preventDefault(); event.stopPropagation(); setExpanded(value => !value); }}
      onKeyDown={event => {
        if (event.key === "Enter" || event.key === " " || (event.key === "Escape" && expanded)) {
          event.preventDefault();
          event.stopPropagation();
          setExpanded(value => !value);
        }
      }}><InfoIcon size={14} /></span>
    <span className="setting-explanation" id={id} hidden={!expanded}
      onClick={event => { event.preventDefault(); event.stopPropagation(); }}>{text}</span>
  </>;
}
