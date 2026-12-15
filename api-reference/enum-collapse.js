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

  function buildBox(values) {
    var count = values.length;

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
    values.forEach(function (value) {
      content.appendChild(value.cloneNode(true));
    });

    function update() {
      label.textContent = (details.open ? "Hide " : "Show ") + count + " options";
    }
    details.addEventListener("toggle", update);
    update();

    details.appendChild(summary);
    details.appendChild(content);
    return details;
  }

  function setup(list) {
    var values = valuesOf(list);
    if (values.length <= MIN_VALUES) {
      list.setAttribute("data-hs-enum", "short");
      return;
    }
    list.setAttribute("data-hs-enum", "collapsed");
    list.appendChild(buildBox(values));
  }

  function scan() {
    var candidates = document.querySelectorAll("div.whitespace-pre-wrap:not([data-hs-enum])");
    candidates.forEach(function (el) {
      var first = el.firstChild;
      if (first && first.nodeType === 3 && first.textContent.trim().indexOf(LABEL) === 0) {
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
  new MutationObserver(schedule).observe(document.body, { childList: true, subtree: true });
  window.addEventListener("mintlify:navigate", schedule);
})();
