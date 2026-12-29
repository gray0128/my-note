import { t } from "../i18n";
import { createIcon } from "../icons";

export function formatShortBlockId(id: string): string {
  if (id.length > 14) {
    return `${id.slice(0, 8)}…${id.slice(-4)}`;
  }
  return id;
}

export interface ReadOnlyBlockActionsOptions {
  blockId: string;
  isRenderable: boolean;
  isMarkdown: boolean;
  viewMode: "preview" | "source";
  hasContent: boolean;
  onToggleMode: () => void;
  onCopyRich: () => void;
  onCopyContent: () => void;
  onCopyId: () => void;
}

export function buildReadOnlyBlockActions(opts: ReadOnlyBlockActionsOptions): HTMLElement {
  const actions = document.createElement("div");
  actions.className = "ro-block-actions";

  if (opts.hasContent) {
    if (opts.isRenderable) {
      const modeBtn = document.createElement("button");
      modeBtn.type = "button";
      modeBtn.className = "btn btn-sm";
      modeBtn.dataset.testid = `pwa-toggle-mode-${opts.blockId}`;
      modeBtn.setAttribute("aria-pressed", String(opts.viewMode === "preview"));
      modeBtn.textContent =
        opts.viewMode === "preview" ? t("block.modeSource") : t("block.modePreview");
      modeBtn.addEventListener("click", opts.onToggleMode);
      actions.appendChild(modeBtn);
    }

    if (opts.isMarkdown && opts.viewMode === "preview") {
      const copyRichBtn = document.createElement("button");
      copyRichBtn.type = "button";
      copyRichBtn.className = "btn btn-sm btn-has-icon";
      copyRichBtn.dataset.testid = `pwa-copy-rich-${opts.blockId}`;
      const crLbl = document.createElement("span");
      crLbl.textContent = t("block.copyRich");
      copyRichBtn.append(createIcon("file-rich", "xs"), crLbl);
      copyRichBtn.addEventListener("click", opts.onCopyRich);
      actions.appendChild(copyRichBtn);
    }

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn btn-sm btn-has-icon";
    copyBtn.dataset.testid = `copy-${opts.blockId}`;
    const cLbl = document.createElement("span");
    cLbl.textContent = t("block.copy");
    copyBtn.append(createIcon("copy", "xs"), cLbl);
    copyBtn.addEventListener("click", opts.onCopyContent);
    actions.appendChild(copyBtn);
  }

  const copyIdBtn = document.createElement("button");
  copyIdBtn.type = "button";
  copyIdBtn.className = "btn btn-sm btn-has-icon";
  copyIdBtn.dataset.testid = `copy-id-${opts.blockId}`;
  copyIdBtn.title = t("block.copyIdTitle");
  copyIdBtn.setAttribute("aria-label", t("block.copyIdTitle"));
  const idLbl = document.createElement("span");
  idLbl.textContent = t("block.copyId");
  copyIdBtn.append(createIcon("hash", "xs"), idLbl);
  copyIdBtn.addEventListener("click", opts.onCopyId);
  actions.appendChild(copyIdBtn);

  return actions;
}
