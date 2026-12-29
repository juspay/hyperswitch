// Collapses long "Available options" enum lists on API reference pages into an
// expandable box styled like Mintlify's "Show child attributes" control.
// Mintlify has no setting for this, so this script finds the rendered lists and
// adds the box. If Mintlify changes its markup, the lists simply show in full.
(function () {
  var MIN_VALUES = 10;
  var LABEL = "Available options";
  var CHEVRON =
    "https://d3gk2c5xim1je2.cloudfront.net/v7.1.0/regular/angle-right.svg";

  function valuesOf(list) {
    return Array.prototype.filter.call(list.children, function (el) {
      return el.classList.contains("inline-block");
    });
  }

  function renderValues(content, values) {
    content.replaceChildren();
    values.forEach(function (value) {
      content.appendChild(value.cloneNode(true));
    });
  }

  function buildBox(values) {
    var details = document.createElement("details");
    details.className = "hs-enum-box expandable mt-4 rounded-xl border-standard";

    var summary = document.createElement("summary");
    summary.className =
      "not-prose flex w-full cursor-pointer flex-row content-center items-center text-sm rounded-xl px-3.5 py-3 " +
      "text-stone-600 hover:bg-stone-50/50 hover:text-stone-900 dark:text-stone-300 dark:hover:bg-white/5 " +
      "dark:hover:text-stone-200 list-none";

    var icon = document.createElement("span");
    icon.className = "hs-enum-chevron inline-block size-2.5 bg-stone-400";
    icon.setAttribute("aria-hidden", "true");
    icon.style.webkitMaskImage = "url(" + CHEVRON + ")";
    icon.style.maskImage = "url(" + CHEVRON + ")";

    var text = document.createElement("div");
    text.className = "ml-3 text-left leading-tight";
    var label = document.createElement("p");
    label.className = "m-0";
    text.appendChild(label);

    summary.appendChild(icon);
    summary.appendChild(text);

    var content = document.createElement("div");
    content.className =
      "hs-enum-content mx-3 border-stone-100 border-t px-2 py-3 dark:border-white/10";
    renderValues(content, values);

    function update() {
      label.textContent = details.open ? "Hide options" : "Show options";
    }
    details.addEventListener("toggle", update);
    update();

    details.appendChild(summary);
    details.appendChild(content);
    return details;
  }

  function setup(list) {
    var values = valuesOf(list);
    var box = list.querySelector(":scope > .hs-enum-box");
    if (values.length <= MIN_VALUES) {
      if (box) box.remove();
      list.setAttribute("data-hs-enum", "short");
      return;
    }
    list.setAttribute("data-hs-enum", "collapsed");
    if (box) {
      renderValues(box.querySelector(".hs-enum-content"), values);
    } else {
      list.appendChild(buildBox(values));
    }
  }

  function isOptionsList(list) {
    var first = list.firstChild;
    return first && first.nodeType === 3 && first.textContent.trim().indexOf(LABEL) === 0;
  }

  var changedLists = new Set();

  function scan() {
    changedLists.forEach(function (list) {
      if (!list.isConnected) return;
      if (isOptionsList(list)) {
        setup(list);
      } else {
        var box = list.querySelector(":scope > .hs-enum-box");
        if (box) box.remove();
        list.removeAttribute("data-hs-enum");
      }
    });
    changedLists.clear();
    var candidates = document.querySelectorAll("div.whitespace-pre-wrap:not([data-hs-enum])");
    candidates.forEach(function (el) {
      if (isOptionsList(el)) {
        setup(el);
      }
    });
  }

  var pending = false;
  function schedule() {
    if (pending) return;
    pending = true;
    window.requestAnimationFrame(function () {
      pending = false;
      scan();
    });
  }

  scan();
  new MutationObserver(function (records) {
    records.forEach(function (record) {
      var target = record.target;
      var el = target.nodeType === 1 ? target : target.parentElement;
      if (!el || el.closest(".hs-enum-box")) return;
      var list = el.closest("[data-hs-enum]");
      if (!list) return;

      // Recheck changed source lists on the next scan, ignoring our own box insertion.
      var added = record.addedNodes;
      if (added.length === 1 && !record.removedNodes.length &&
          added[0].nodeType === 1 && added[0].matches(".hs-enum-box")) return;
      changedLists.add(list);
    });
    schedule();
  }).observe(document.body, { childList: true, subtree: true, characterData: true });
  window.addEventListener("mintlify:navigate", schedule);
})();
