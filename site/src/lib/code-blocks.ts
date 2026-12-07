/**
 * Code blocks in the browser: the copy button, and `data-more` on a block while
 * its code runs past the right edge, which shows a fade there (prose.css). The
 * `.code-block` wrappers and labels are built at build time
 * (src/markdown/rehype-code-blocks.ts, and by hand on the home page).
 */

function addCopyButton(block: HTMLElement, pre: HTMLPreElement) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "copy-button";
  button.textContent = "Copy";
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(pre.querySelector("code")?.innerText ?? pre.innerText);
      button.textContent = "Copied";
    } catch {
      // No clipboard access: select the code so the reader can copy it.
      const range = document.createRange();
      range.selectNodeContents(pre);
      getSelection()?.removeAllRanges();
      getSelection()?.addRange(range);
      button.textContent = "Selected";
    }
    setTimeout(() => (button.textContent = "Copy"), 1500);
  });
  block.append(button);
}

function trackOverflow(block: HTMLElement, pre: HTMLPreElement) {
  // A hidden code-group panel measures 0 wide; the observer fires again when shown.
  const update = () => block.toggleAttribute("data-more", pre.scrollLeft + pre.clientWidth < pre.scrollWidth - 1);
  pre.addEventListener("scroll", update, { passive: true });
  new ResizeObserver(update).observe(pre);
  update();
}

const copyResetters = new WeakMap<HTMLButtonElement, () => void>();

export function enhanceCopyButtons(root: ParentNode = document) {
  for (const button of root.querySelectorAll<HTMLButtonElement>("button[data-copy]")) {
    const label = button.querySelector<HTMLElement>(".install-copy-label") ?? button;
    const code = button.querySelector<HTMLElement>("code");
    const defaultLabel = label.textContent ?? "Copy";
    let timer: ReturnType<typeof setTimeout> | undefined;

    const reset = () => {
      if (timer) clearTimeout(timer);
      timer = undefined;
      label.textContent = defaultLabel;
      delete button.dataset.copied;
    };
    copyResetters.set(button, reset);

    button.addEventListener("click", async () => {
      const text = button.dataset.copy ?? "";
      try {
        await navigator.clipboard.writeText(text);
        label.textContent = "Copied";
      } catch {
        if (code) {
          const range = document.createRange();
          range.selectNodeContents(code);
          getSelection()?.removeAllRanges();
          getSelection()?.addRange(range);
        }
        label.textContent = "Selected";
      }
      button.dataset.copied = "true";
      if (timer) clearTimeout(timer);
      timer = setTimeout(reset, 1500);
    });
  }
}

export function enhanceInstallPickers(root: ParentNode = document) {
  for (const picker of root.querySelectorAll<HTMLElement>("[data-install-picker]")) {
    const tabs = [...picker.querySelectorAll<HTMLButtonElement>("button[data-install-command]")];
    const copyButton = picker.querySelector<HTMLButtonElement>("button[data-copy]");
    const code = copyButton?.querySelector<HTMLElement>("code");
    if (!tabs.length || !copyButton || !code) continue;

    for (const tab of tabs) {
      tab.addEventListener("click", () => {
        if (tab.getAttribute("aria-pressed") === "true") return;
        const command = tab.dataset.installCommand;
        if (!command) return;
        for (const other of tabs) {
          other.setAttribute("aria-pressed", String(other === tab));
        }
        copyButton.dataset.copy = command;
        copyButton.setAttribute("aria-label", `Copy install command: ${command}`);
        code.textContent = command;
        copyResetters.get(copyButton)?.();
      });
    }
  }
}

export function enhanceCodeBlocks(root: ParentNode = document) {
  for (const block of root.querySelectorAll<HTMLElement>(".code-block")) {
    const pre = block.querySelector<HTMLPreElement>(":scope > pre");
    if (!pre) continue;
    addCopyButton(block, pre);
    trackOverflow(block, pre);
  }
  enhanceCopyButtons(root);
  enhanceInstallPickers(root);
}
