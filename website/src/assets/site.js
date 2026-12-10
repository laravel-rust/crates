// Copy buttons, and the contents box that starts closed on a narrow screen.

for (const button of document.querySelectorAll(".copy")) {
  button.addEventListener("click", async () => {
    const holder = button.closest(".code, .command");
    const code = holder?.querySelector("pre") ?? holder?.querySelector("code");
    if (!code) return;
    const text = code.innerText.replace(/\n$/, "");
    let label = "Copied";
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const range = document.createRange();
      range.selectNodeContents(code);
      getSelection().removeAllRanges();
      getSelection().addRange(range);
      label = "Selected";
    }
    button.textContent = label;
    button.dataset.copied = "";
    setTimeout(() => {
      button.textContent = "Copy";
      delete button.dataset.copied;
    }, 1600);
  });
}

const contents = document.querySelector(".sidebar-box");
if (contents && matchMedia("(max-width: 62rem)").matches) contents.open = false;
