// Read the page for a program: its text, and what can be clicked or typed into in the
// part that is scrolled into view. The answer is the JSON of `Request::Look`.
(() => {
  const PICK =
    'a[href],button,input,textarea,select,summary,[role="button"],[role="link"],' +
    '[role="checkbox"],[role="radio"],[role="tab"],[role="menuitem"],[role="option"],' +
    '[role="switch"],[role="combobox"],[role="textbox"],[contenteditable=""],' +
    '[contenteditable="true"],[onclick]';
  const MOST = 200;
  const width = window.innerWidth;
  const height = window.innerHeight;
  const short = (text, most) => {
    const line = String(text || "").replace(/\s+/g, " ").trim();
    return line.length > most ? line.slice(0, most) + "..." : line;
  };
  const found = [];
  const gather = (root) => {
    for (const element of root.querySelectorAll("*")) {
      if (element.matches(PICK)) found.push(element);
      if (element.shadowRoot) gather(element.shadowRoot);
    }
  };
  gather(document);

  const kindOf = (element) => {
    const tag = element.tagName.toLowerCase();
    const role = element.getAttribute("role");
    if (role) return role;
    if (tag === "a") return "link";
    if (tag === "input") return (element.type || "text") + " field";
    if (tag === "textarea") return "text field";
    if (tag === "select") return "list";
    if (tag === "button" || tag === "summary") return "button";
    return element.isContentEditable ? "text field" : "button";
  };
  const nameOf = (element) => {
    const label = element.labels && element.labels[0];
    const image = element.querySelector("img[alt]");
    return short(
      element.getAttribute("aria-label") ||
        (label && label.innerText) ||
        (element.tagName !== "SELECT" && element.innerText) ||
        element.getAttribute("placeholder") ||
        element.getAttribute("title") ||
        (image && image.alt) ||
        (/^(button|submit|reset)$/.test(element.type || "") && element.value) ||
        element.getAttribute("name"),
      100,
    );
  };
  const valueOf = (element) => {
    const type = element.type || "";
    // What is in a password field is not read off the page, and neither is what is in
    // one that the site has switched to show its text.
    const secret = /password/.test(element.getAttribute("autocomplete") || "");
    if (type === "password" || type === "hidden" || secret) return "";
    if (type === "checkbox" || type === "radio") return element.checked ? "checked" : "";
    if (element.tagName === "SELECT") {
      const chosen = element.selectedOptions[0];
      return short(chosen && chosen.text, 100);
    }
    const typed = element.tagName === "INPUT" || element.tagName === "TEXTAREA";
    return typed && !/^(button|submit|reset|file)$/.test(type) ? short(element.value, 100) : "";
  };

  const elements = [];
  for (const element of found) {
    if (elements.length >= MOST) break;
    if (element.disabled) continue;
    // A link that wraps onto a second line has two boxes, and the middle of both
    // together can be outside of each.
    const box = [...element.getClientRects()].find((r) => r.width > 1 && r.height > 1);
    if (!box) continue;
    const left = Math.max(box.left, 0);
    const right = Math.min(box.right, width);
    const top = Math.max(box.top, 0);
    const bottom = Math.min(box.bottom, height);
    if (right - left < 1 || bottom - top < 1) continue;
    const x = Math.round((left + right) / 2);
    const y = Math.round((top + bottom) / 2);
    // Something that lies under a banner or a dialog cannot be clicked.
    const hit = element.getRootNode().elementFromPoint(x, y);
    const label = element.labels && element.labels[0];
    const reached =
      hit && (element.contains(hit) || hit.contains(element) || (label && label.contains(hit)));
    if (!reached) continue;
    elements.push({
      kind: kindOf(element),
      name: nameOf(element),
      value: valueOf(element),
      href: element.tagName === "A" ? String(element.href) : "",
      x,
      y,
    });
  }
  const page = document.documentElement;
  const answer = JSON.stringify({
    url: location.href,
    title: document.title,
    width,
    height,
    scroll: Math.round(window.scrollY),
    length: page ? page.scrollHeight : 0,
    elements,
    text: ((document.body && document.body.innerText) || "").trim().slice(0, 1000000),
  });
  // Half of an emoji, which a page can hold and the cuts above can make, is written as
  // an escape that a strict reader refuses. Other escapes are passed over whole.
  return answer.replace(/\\(?:u(d[89a-f][0-9a-f]{2})|.)/g, (escape, half) =>
    half ? "\ufffd" : escape,
  );
})()
