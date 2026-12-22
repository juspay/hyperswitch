/* eslint-disable no-console */
/* global Chart */

// Dashboard JavaScript
let dashboardData = null;
let connectorChart = null;
let distributionChart = null;
let avgDurationChart = null;

// Selected report environment (integ / sandbox), persisted across reloads
function getCurrentEnv() {
  return localStorage.getItem("dashboardEnv") || "integ";
}

// Base path for report JSON files. Locally this is always the generated
// dashboard data; on the hosted site it depends on the selected environment.
function getReportsBasePath() {
  const isHosted = window.location.hostname === "integ.hyperswitch.io";
  if (!isHosted) return "../cypress/reports";
  return getCurrentEnv() === "sandbox" ? "./reports/sandbox" : "./reports";
}

// Convert connector name to PascalCase
function toPascalCase(str) {
  return str
    .toLowerCase()
    .split("_")
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join("");
}

// Format an integer with thousands separators (25074 -> "25,074")
function fmt(n) {
  return Number(n || 0).toLocaleString("en-US");
}

// Percentage of part in whole, one decimal; "0" when whole is 0
function pct(part, whole) {
  return whole > 0 ? ((part / whole) * 100).toFixed(1) : "0";
}

function skippedOf(data) {
  return (data.skipped || 0) + (data.pending || 0);
}

// Pass rate over executed tests only (skipped/pending excluded)
function passRate(data) {
  const executed = (data.passed || 0) + (data.failed || 0);
  return executed > 0 ? (data.passed / executed) * 100 : null;
}

// Connectors that actually ran tests, sorted by the given key
function getActiveConnectors(sortBy = "failed") {
  const entries = Object.entries(dashboardData.connectors).filter(
    ([, data]) => data.totalTests > 0
  );
  const byName = (a, b) => a[0].localeCompare(b[0]);
  const sorters = {
    name: byName,
    failed: (a, b) =>
      b[1].failed - a[1].failed ||
      (passRate(a[1]) ?? 101) - (passRate(b[1]) ?? 101) ||
      byName(a, b),
    passRate: (a, b) =>
      (passRate(a[1]) ?? 101) - (passRate(b[1]) ?? 101) || byName(a, b),
    duration: (a, b) =>
      (b[1].executionTime || 0) - (a[1].executionTime || 0) || byName(a, b),
  };
  return entries.sort(sorters[sortBy] || byName);
}

// Initialize the dashboard
document.addEventListener("DOMContentLoaded", () => {
  loadTheme();
  setupUI();
  loadDashboardData();
  setupEventListeners();

  // Refresh data every 30 seconds
  setInterval(loadDashboardData, 30000);
});

// Setup UI based on environment
function setupUI() {
  const isHosted = window.location.hostname === "integ.hyperswitch.io";

  // Show/hide report loader for hosted environment
  const reportLoader = document.getElementById("reportLoader");
  if (isHosted) {
    reportLoader.style.display = "flex";
  }

  // Restore the saved environment selection
  const envSelect = document.getElementById("envFilter");
  if (envSelect) envSelect.value = getCurrentEnv();
}

// Setup event listeners
function setupEventListeners() {
  document
    .getElementById("refreshBtn")
    .addEventListener("click", loadDashboardData);
  document
    .getElementById("loadLatestBtn")
    .addEventListener("click", loadLatestReport);
  document.getElementById("themeToggle").addEventListener("click", toggleTheme);

  const envFilter = document.getElementById("envFilter");
  if (envFilter) {
    envFilter.addEventListener("change", (e) => {
      localStorage.setItem("dashboardEnv", e.target.value);
      loadDashboardData();
    });
  }
  document
    .getElementById("connectorFilter")
    .addEventListener("change", filterData);
  document
    .getElementById("statusFilter")
    .addEventListener("change", filterData);
  document.getElementById("sortFilter").addEventListener("change", filterData);

  // Failed-test filters only re-render the failed list
  ["failedConnectorFilter", "failedFileFilter", "failedErrorFilter"].forEach(
    (id) =>
      document.getElementById(id).addEventListener("change", refreshFailedTests)
  );
  let searchTimer = null;
  document.getElementById("failedSearch").addEventListener("input", () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(refreshFailedTests, 150);
  });
  document
    .getElementById("failedClearFilters")
    .addEventListener("click", () => {
      document.getElementById("failedSearch").value = "";
      document.getElementById("failedConnectorFilter").value = "";
      document.getElementById("failedFileFilter").value = "";
      document.getElementById("failedErrorFilter").value = "";
      refreshFailedTests();
    });

  // Attach once here: updateDashboard runs on every refresh, and adding the
  // listener there stacked handlers so a click toggled an even number of times.
  setupFailedTestsCollapsible();

  // Add event listeners for hosted environment features
  const loadReportBtn = document.getElementById("loadReportBtn");
  const reportNameInput = document.getElementById("reportNameInput");

  if (loadReportBtn) {
    loadReportBtn.addEventListener("click", loadSpecificReport);
  }

  if (reportNameInput) {
    // Allow Enter key to load report
    reportNameInput.addEventListener("keypress", (e) => {
      if (e.key === "Enter") {
        loadSpecificReport();
      }
    });
  }
}

// Load dashboard data
async function loadDashboardData() {
  try {
    let response;

    // Simple logic: local uses dashboard-data.json, hosted uses report_latest.json
    if (window.location.hostname === "integ.hyperswitch.io") {
      // Hosted environment - use latest report
      response = await fetch(`${getReportsBasePath()}/report_latest.json`);
    } else {
      // Local environment - use dashboard data
      response = await fetch(`${getReportsBasePath()}/dashboard-data.json`);
    }

    if (!response.ok) {
      throw new Error(`HTTP ${response.status}: ${response.statusText}`);
    }

    dashboardData = await response.json();
    updateDashboard();
  } catch (error) {
    console.error("Error loading dashboard data:", error);
    const environment =
      window.location.hostname === "integ.hyperswitch.io" ? "hosted" : "local";
    showError(
      `Failed to load ${getCurrentEnv().toUpperCase()} dashboard data for ${environment} environment. ${environment === "local" ? "Make sure to run the report generator first." : "Check if the latest report is available."}`
    );
  }
}

// Load latest report (for hosted environment)
async function loadLatestReport() {
  try {
    let response;

    if (window.location.hostname === "integ.hyperswitch.io") {
      // Hosted environment - load latest report
      response = await fetch(`${getReportsBasePath()}/report_latest.json`);
    } else {
      // Local environment - just reload the dashboard data
      response = await fetch(`${getReportsBasePath()}/dashboard-data.json`);
    }

    if (!response.ok) {
      throw new Error(`HTTP ${response.status}: ${response.statusText}`);
    }

    dashboardData = await response.json();
    updateDashboard();

    // Show success message
    showSuccess("Latest report loaded successfully!");
  } catch (error) {
    console.error("Error loading latest report:", error);
    showError(
      "Failed to load latest report. Please check if the report is available."
    );
  }
}

// Load specific report by name (for hosted environment)
async function loadSpecificReport() {
  const reportNameInput = document.getElementById("reportNameInput");
  const reportName = reportNameInput.value.trim();

  if (!reportName) {
    showError("Please enter a report name.");
    return;
  }

  try {
    // Add .json extension if not present
    const fileName = reportName.endsWith(".json")
      ? reportName
      : `${reportName}.json`;
    const response = await fetch(`${getReportsBasePath()}/${fileName}`);

    if (!response.ok) {
      throw new Error(`HTTP ${response.status}: ${response.statusText}`);
    }

    dashboardData = await response.json();
    updateDashboard();

    // Show success message
    showSuccess(`Report "${fileName}" loaded successfully!`);

    // Clear the input
    reportNameInput.value = "";
  } catch (error) {
    console.error("Error loading specific report:", error);
    showError(
      `Failed to load report "${reportName}". Please check if the report exists.`
    );
  }
}

// Update dashboard with loaded data
function updateDashboard() {
  if (!dashboardData) return;

  // Update last updated time (this is the test run timestamp)
  const envLabel = getCurrentEnv().toUpperCase();
  document.getElementById("lastUpdated").textContent =
    `Last ${envLabel} Test Run: ${new Date(dashboardData.timestamp).toLocaleString()}`;

  // Update summary cards
  updateSummaryCards();

  // Update charts
  updateCharts();

  // Update connector filters
  updateConnectorFilters();

  // Apply filters
  filterData();
}

// Update summary cards
function updateSummaryCards() {
  const active = getActiveConnectors();
  const withFailures = active.filter(([, data]) => data.failed > 0).length;

  const total = dashboardData.totalTests;
  const passed = dashboardData.totalPassed;
  const failed = dashboardData.totalFailed;
  const skipped = dashboardData.totalSkipped + dashboardData.totalPending;
  const executed = passed + failed;
  const rate = passRate({ passed, failed });

  const set = (id, text) => {
    document.getElementById(id).textContent = text;
  };

  set("totalConnectors", fmt(active.length));
  set(
    "connectorsCaption",
    withFailures > 0 ? `${withFailures} with failures` : "all green"
  );

  set("totalTests", fmt(total));
  set("totalTestsCaption", `${fmt(executed)} executed`);

  set("totalPassed", fmt(passed));
  set("passedCaption", `${pct(passed, total)}% of total`);

  set("totalFailed", fmt(failed));
  set("failedCaption", `${pct(failed, total)}% of total`);

  set("totalSkipped", fmt(skipped));
  set("skippedCaption", `${pct(skipped, total)}% of total`);

  set("successRate", rate === null ? "–" : `${rate.toFixed(1)}%`);
}

// Format duration from milliseconds
function formatDuration(ms) {
  const seconds = Math.floor(ms / 1000);
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);

  if (hours > 0) {
    return `${hours}h ${minutes % 60}m`;
  } else if (minutes > 0) {
    return `${minutes}m ${seconds % 60}s`;
  } else {
    return `${seconds}s`;
  }
}

// Get chart colors based on theme
function getChartColors() {
  const isDark = document.body.classList.contains("dark-theme");
  return {
    textColor: isDark ? "#e0e0e0" : "#212529",
    gridColor: isDark ? "#2d2d2d" : "#e9ecef",
    executionLineColor: "#f59e0b",
    scales: {
      x: {
        ticks: {
          color: isDark ? "#e0e0e0" : "#212529",
        },
        grid: {
          color: isDark ? "#2d2d2d" : "#e9ecef",
        },
      },
      y: {
        ticks: {
          color: isDark ? "#e0e0e0" : "#212529",
        },
        grid: {
          color: isDark ? "#2d2d2d" : "#e9ecef",
        },
      },
    },
  };
}

// Update charts
function updateCharts() {
  updateCombinedChart();
  updateDistributionChart();
  updateAvgDurationChart();
}

// Update combined chart (test results + execution time)
function updateCombinedChart() {
  const ctx = document.getElementById("connectorChart").getContext("2d");
  const colors = getChartColors();

  // Most failures first so problem connectors are on the left
  const active = getActiveConnectors("failed");
  const datasets = [
    {
      label: "Passed",
      data: active.map(([, d]) => d.passed),
      backgroundColor: "#04c38d",
      stack: "tests",
    },
    {
      label: "Failed",
      data: active.map(([, d]) => d.failed),
      backgroundColor: "#ef4444",
      stack: "tests",
    },
    {
      label: "Skipped/Pending",
      data: active.map(([, d]) => skippedOf(d)),
      backgroundColor: "#3b82f6",
      stack: "tests",
    },
  ];

  if (connectorChart) {
    connectorChart.destroy();
  }

  connectorChart = new Chart(ctx, {
    type: "bar",
    data: {
      labels: active.map(([name]) => toPascalCase(name)),
      datasets: datasets,
    },
    options: {
      responsive: true,
      maintainAspectRatio: false,
      scales: {
        x: {
          stacked: true,
          ticks: {
            color: colors.textColor,
            autoSkip: false,
            maxRotation: 60,
            minRotation: 45,
            font: { size: 11 },
          },
          grid: { display: false },
        },
        y: {
          stacked: true,
          beginAtZero: true,
          title: {
            display: true,
            text: "Number of Tests",
            color: colors.textColor,
          },
          ticks: {
            color: colors.textColor,
            callback: (value) => fmt(value),
          },
          grid: { color: colors.gridColor },
        },
      },
      plugins: {
        legend: {
          position: "top",
          labels: { color: colors.textColor },
        },
        tooltip: {
          mode: "index",
          intersect: false,
          callbacks: {
            label: (context) =>
              `${context.dataset.label}: ${fmt(context.parsed.y)}`,
            footer: (items) => {
              const data = active[items[0].dataIndex][1];
              const rate = passRate(data);
              return [
                `Total: ${fmt(data.totalTests)}`,
                `Pass rate: ${rate === null ? "–" : rate.toFixed(1) + "%"}`,
                `Duration: ${formatDuration(data.executionTime || 0)}`,
              ];
            },
          },
        },
      },
    },
  });
}

// Update distribution chart
function updateDistributionChart() {
  const ctx = document.getElementById("distributionChart").getContext("2d");
  const colors = getChartColors();

  const data = {
    labels: ["Passed", "Failed", "Skipped/Pending"],
    datasets: [
      {
        data: [
          dashboardData.totalPassed,
          dashboardData.totalFailed,
          dashboardData.totalSkipped + dashboardData.totalPending,
        ],
        backgroundColor: ["#04c38d", "#ef4444", "#3b82f6"],
      },
    ],
  };

  if (distributionChart) {
    distributionChart.destroy();
  }

  distributionChart = new Chart(ctx, {
    type: "doughnut",
    data: data,
    options: {
      responsive: true,
      maintainAspectRatio: false,
      cutout: "60%",
      plugins: {
        legend: {
          position: "right",
          labels: {
            color: colors.textColor,
          },
        },
        tooltip: {
          callbacks: {
            label: function (context) {
              const label = context.label || "";
              const value = context.parsed || 0;
              const total = dashboardData.totalTests;
              return `${label}: ${fmt(value)} (${pct(value, total)}%)`;
            },
          },
        },
      },
    },
  });
}

// Update average duration chart
function updateAvgDurationChart() {
  const ctx = document.getElementById("avgDurationChart").getContext("2d");
  const colors = getChartColors();

  // Longest-running connectors first
  const active = getActiveConnectors("duration");
  const minutes = active.map(([, d]) =>
    Number(((d.executionTime || 0) / 1000 / 60).toFixed(1))
  );

  if (avgDurationChart) {
    avgDurationChart.destroy();
  }

  avgDurationChart = new Chart(ctx, {
    type: "bar",
    data: {
      labels: active.map(([name]) => toPascalCase(name)),
      datasets: [
        {
          label: "Execution time (min)",
          data: minutes,
          backgroundColor: colors.executionLineColor,
        },
      ],
    },
    options: {
      responsive: true,
      maintainAspectRatio: false,
      scales: {
        x: {
          ticks: {
            color: colors.textColor,
            autoSkip: false,
            maxRotation: 60,
            minRotation: 45,
            font: { size: 10 },
          },
          grid: { display: false },
        },
        y: {
          beginAtZero: true,
          title: {
            display: true,
            text: "Minutes",
            color: colors.textColor,
          },
          ticks: { color: colors.textColor },
          grid: { color: colors.gridColor },
        },
      },
      plugins: {
        legend: { display: false },
        tooltip: {
          callbacks: {
            label: (context) => {
              const data = active[context.dataIndex][1];
              const avg =
                (data.executionTime || 0) / (data.totalTests || 1) / 1000;
              return [
                `${formatDuration(data.executionTime || 0)} total`,
                `~${avg.toFixed(1)}s per test`,
              ];
            },
          },
        },
      },
    },
  });
}

// Update connector filters
function updateConnectorFilters() {
  const filterSelect = document.getElementById("connectorFilter");
  const previous = filterSelect.value;
  filterSelect.innerHTML = '<option value="">All Connectors</option>';

  // Only show connectors with tests, alphabetically
  getActiveConnectors("name").forEach(([connector]) => {
    const option = document.createElement("option");
    option.value = connector;
    option.textContent = toPascalCase(connector);
    filterSelect.appendChild(option);
  });

  // Keep the user's selection across auto-refreshes
  if (previous && dashboardData.connectors[previous]) {
    filterSelect.value = previous;
  }
}

// Filter data based on selections
function filterData() {
  const connectorFilter = document.getElementById("connectorFilter").value;
  const statusFilter = document.getElementById("statusFilter").value;

  // Update tables
  updateConnectorTables(connectorFilter);

  // Update failed tests
  updateFailedTests(connectorFilter, statusFilter);
}

// Update connector tables
function updateConnectorTables(connectorFilter) {
  const container = document.getElementById("connectorTables");
  const sortBy = document.getElementById("sortFilter").value;

  // Remember which connectors were expanded so auto-refresh keeps them open
  const expanded = new Set(
    [...container.querySelectorAll(".connector-table:not(.collapsed)")].map(
      (el) => el.dataset.connector
    )
  );
  container.innerHTML = "";

  getActiveConnectors(sortBy).forEach(([connector, data]) => {
    if (connectorFilter && connector !== connectorFilter) {
      return;
    }

    const tableDiv = createConnectorTable(connector, data);
    if (expanded.has(connector)) tableDiv.classList.remove("collapsed");
    container.appendChild(tableDiv);
  });
}

// Count badge: coloured by status only when non-zero, neutral grey for 0
function statusBadge(status, count) {
  const cls = count > 0 ? status : "zero";
  return `<span class="status ${cls}">${fmt(count)}</span>`;
}

// Create connector table
function createConnectorTable(connector, data) {
  const div = document.createElement("div");
  div.className = "connector-table collapsed";
  div.dataset.connector = connector;

  const header = document.createElement("h3");
  const total = data.totalTests;
  const skipped = skippedOf(data);
  const rate = passRate(data);
  if (data.failed > 0) div.classList.add("has-failures");

  const rateClass =
    rate === null ? "" : rate >= 95 ? "good" : rate >= 80 ? "warn" : "bad";
  const minutes = data.executionTime
    ? `${(data.executionTime / 1000 / 60).toFixed(1)} min`
    : "–";

  // Fixed columns so numbers line up across rows
  header.innerHTML = `
        <span class="conn-name">${toPascalCase(connector)}</span>
        <span class="conn-bar" title="${fmt(data.passed)} passed / ${fmt(data.failed)} failed / ${fmt(skipped)} skipped">
            <span class="seg passed" style="width: ${pct(data.passed, total)}%"></span><span class="seg failed" style="width: ${pct(data.failed, total)}%"></span><span class="seg skipped" style="width: ${pct(skipped, total)}%"></span>
        </span>
        <span class="conn-stat"><b>${fmt(total)}</b> tests</span>
        <span class="conn-stat passed"><b>${fmt(data.passed)}</b> passed</span>
        <span class="conn-stat failed ${data.failed > 0 ? "" : "zero"}"><b>${fmt(data.failed)}</b> failed</span>
        <span class="conn-stat skipped"><b>${fmt(skipped)}</b> skipped</span>
        <span class="conn-stat">${minutes}</span>
        <span class="pass-rate ${rateClass}" title="Pass rate of executed tests">${rate === null ? "–" : rate.toFixed(1) + "%"}</span>
    `;

  // Add click handler to toggle collapse
  header.addEventListener("click", () => {
    div.classList.toggle("collapsed");
  });

  div.appendChild(header);

  const table = document.createElement("table");
  table.innerHTML = `
        <thead>
            <tr>
                <th>Test File</th>
                <th>Passed</th>
                <th>Failed</th>
                <th>Skipped/Pending</th>
                <th>Total</th>
            </tr>
        </thead>
        <tbody>
            ${Object.entries(data.testsByFile)
              .map(([file, fileData]) => {
                const fileName = file.split("/").pop();
                const skippedPending = fileData.skipped + fileData.pending;
                return `
                        <tr>
                            <td>${fileName}</td>
                            <td>${statusBadge("passed", fileData.passed)}</td>
                            <td>${statusBadge("failed", fileData.failed)}</td>
                            <td>${statusBadge("skipped", skippedPending)}</td>
                            <td>${fileData.passed + fileData.failed + skippedPending}</td>
                        </tr>
                    `;
              })
              .join("")}
        </tbody>
        <tfoot>
            <tr>
                <th>Total</th>
                <th>${statusBadge("passed", data.passed)}</th>
                <th>${statusBadge("failed", data.failed)}</th>
                <th>${statusBadge("skipped", data.skipped + data.pending)}</th>
                <th>${data.totalTests}</th>
            </tr>
        </tfoot>
    `;

  div.appendChild(table);
  return div;
}

// Create a failed test element
function createFailedTestElement(test, index) {
  const testDiv = document.createElement("div");
  testDiv.className = "failed-test-item";

  // Create header
  const header = document.createElement("h4");
  header.textContent = `${index + 1}. ${test.fullTitle}`;
  testDiv.appendChild(header);

  // Create test details
  const details = createTestDetails(test);
  testDiv.appendChild(details);

  // Add error message if exists
  if (test.error) {
    const errorDiv = createErrorMessage(test.error);
    testDiv.appendChild(errorDiv);
  }

  // x-request-ids captured during the failed attempt (newer reports only)
  if (Array.isArray(test.requestIds) && test.requestIds.length > 0) {
    testDiv.appendChild(createRequestIds(test.requestIds));
  }

  // Add media links
  const mediaLinks = createMediaLinks(test);
  testDiv.appendChild(mediaLinks);

  return testDiv;
}

// Create test details section
function createTestDetails(test) {
  const detailsDiv = document.createElement("div");
  detailsDiv.className = "failed-test-details";

  const details = [
    { label: "Connector", value: toPascalCase(test.connector) },
    { label: "File", value: test.file.split("/").pop() },
    { label: "Duration", value: `${test.duration}ms` },
  ];

  details.forEach(({ label, value }) => {
    const detailDiv = document.createElement("div");
    detailDiv.innerHTML = `<strong>${label}:</strong> <span>${value}</span>`;
    detailsDiv.appendChild(detailDiv);
  });

  return detailsDiv;
}

// Create error message section
function createErrorMessage(error) {
  const errorDiv = document.createElement("div");
  errorDiv.className = "error-message";
  errorDiv.textContent = error.message || "No error message available";
  return errorDiv;
}

// Copy text to the clipboard and briefly confirm on the button
function copyToClipboard(text, button) {
  const done = () => {
    const original = button.textContent;
    button.textContent = "Copied";
    setTimeout(() => {
      button.textContent = original;
    }, 1200);
  };
  if (navigator.clipboard && window.isSecureContext) {
    navigator.clipboard.writeText(text).then(done, () => {});
  } else {
    // Fallback for non-secure contexts (e.g. plain http on a LAN host)
    const area = document.createElement("textarea");
    area.value = text;
    document.body.appendChild(area);
    area.select();
    document.execCommand("copy");
    area.remove();
    done();
  }
}

function createRequestIdRow(label, id) {
  const row = document.createElement("div");
  row.className = "request-id-row";

  const labelSpan = document.createElement("span");
  labelSpan.className = "request-id-label";
  labelSpan.textContent = label;

  const code = document.createElement("code");
  code.textContent = id;

  const copyBtn = document.createElement("button");
  copyBtn.className = "copy-btn";
  copyBtn.type = "button";
  copyBtn.textContent = "Copy";
  copyBtn.addEventListener("click", () => copyToClipboard(id, copyBtn));

  row.append(labelSpan, code, copyBtn);
  return row;
}

// The last id is usually the request whose response failed the assertion
function createRequestIds(requestIds) {
  const wrapper = document.createElement("div");
  wrapper.className = "request-ids";

  const lastId = requestIds[requestIds.length - 1];
  wrapper.appendChild(createRequestIdRow("x-request-id (last)", lastId));

  if (requestIds.length > 1) {
    const all = document.createElement("details");
    const summary = document.createElement("summary");
    summary.textContent = `All ${requestIds.length} request IDs in this test`;
    all.appendChild(summary);
    requestIds.forEach((id, i) => {
      all.appendChild(createRequestIdRow(`#${i + 1}`, id));
    });

    const copyAll = document.createElement("button");
    copyAll.className = "copy-btn";
    copyAll.type = "button";
    copyAll.textContent = "Copy all";
    copyAll.addEventListener("click", () =>
      copyToClipboard(requestIds.join("\n"), copyAll)
    );
    all.appendChild(copyAll);

    wrapper.appendChild(all);
  }

  return wrapper;
}

// Create media links section
function createMediaLinks(test) {
  const mediaDiv = document.createElement("div");
  mediaDiv.className = "media-links";

  const links = [];

  if (test.screenshot) {
    const screenshotLink = document.createElement("a");
    screenshotLink.href = test.screenshot;
    screenshotLink.target = "_blank";
    screenshotLink.textContent = "📸 View Screenshot";
    links.push(screenshotLink);
  }

  if (test.video) {
    const videoLink = document.createElement("a");
    videoLink.href = test.video;
    videoLink.target = "_blank";
    videoLink.textContent = "🎥 View Video";
    links.push(videoLink);
  }

  if (links.length === 0) {
    const noMediaSpan = document.createElement("span");
    noMediaSpan.style.color = "var(--text-secondary)";
    noMediaSpan.textContent = "No media available";
    mediaDiv.appendChild(noMediaSpan);
  } else {
    links.forEach((link) => mediaDiv.appendChild(link));
  }

  return mediaDiv;
}

// Error class from the message prefix, e.g. "AssertionError: ..." -> "AssertionError"
function getErrorType(test) {
  const message = (test.error && test.error.message) || "";
  const match = message.match(/^([A-Za-z]*Error)\b/);
  return match ? match[1] : "Other";
}

// Last two path segments, so same-named specs in different folders stay distinct
function shortSpecPath(file) {
  return (file || "").split("/").slice(-2).join("/");
}

function countBy(tests, keyFn) {
  const counts = new Map();
  tests.forEach((test) => {
    const key = keyFn(test);
    counts.set(key, (counts.get(key) || 0) + 1);
  });
  return counts;
}

// Rebuild a filter select from counts, most frequent first, keeping the
// current choice when it is still available
function fillCountSelect(select, allLabel, counts, labelFn = (v) => v) {
  const previous = select.value;
  select.innerHTML = "";
  select.add(new Option(allLabel, ""));
  [...counts.entries()]
    .sort((a, b) => b[1] - a[1] || String(a[0]).localeCompare(String(b[0])))
    .forEach(([value, count]) => {
      select.add(new Option(`${labelFn(value)} (${count})`, value));
    });
  select.value = counts.has(previous) ? previous : "";
}

function matchesSearch(test, query) {
  if (!query) return true;
  const haystack = [
    test.title,
    test.fullTitle,
    test.file,
    test.connector,
    test.error && test.error.message,
    ...(test.requestIds || []),
  ]
    .filter(Boolean)
    .join("\n")
    .toLowerCase();
  return haystack.includes(query);
}

// Re-render only the failed list with the current page-level filters
function refreshFailedTests() {
  if (!dashboardData) return;
  updateFailedTests(
    document.getElementById("connectorFilter").value,
    document.getElementById("statusFilter").value
  );
}

// Update failed tests section
function updateFailedTests(connectorFilter, statusFilter) {
  const section = document.getElementById("failedTestsSection");
  const container = document.getElementById("failedTestsList");
  container.innerHTML = "";

  // If status filter is set and not "failed", hide the failed tests section
  if (statusFilter && statusFilter !== "failed") {
    section.style.display = "none";
    return;
  }

  // Page-level connector filter applies first
  let baseTests = dashboardData.failedTests || [];
  if (connectorFilter) {
    baseTests = baseTests.filter((test) => test.connector === connectorFilter);
  }

  if (baseTests.length === 0) {
    container.innerHTML = '<p class="text-center">No failed tests! 🎉</p>';
    section.style.display = connectorFilter ? "block" : "none";
    document.getElementById("failedCount").textContent = "(0)";
    return;
  }

  section.style.display = "block";

  // Each filter's options are narrowed by the filters before it
  const connectorSelect = document.getElementById("failedConnectorFilter");
  fillCountSelect(
    connectorSelect,
    "All connectors",
    countBy(baseTests, (test) => test.connector),
    toPascalCase
  );
  const byConnector = connectorSelect.value
    ? baseTests.filter((test) => test.connector === connectorSelect.value)
    : baseTests;

  const fileSelect = document.getElementById("failedFileFilter");
  fillCountSelect(
    fileSelect,
    "All spec files",
    countBy(byConnector, (test) => test.file),
    shortSpecPath
  );
  const byFile = fileSelect.value
    ? byConnector.filter((test) => test.file === fileSelect.value)
    : byConnector;

  const errorSelect = document.getElementById("failedErrorFilter");
  fillCountSelect(
    errorSelect,
    "All error types",
    countBy(byFile, getErrorType)
  );
  const byError = errorSelect.value
    ? byFile.filter((test) => getErrorType(test) === errorSelect.value)
    : byFile;

  const query = document
    .getElementById("failedSearch")
    .value.trim()
    .toLowerCase();
  const filteredTests = byError.filter((test) => matchesSearch(test, query));

  const isFiltered = filteredTests.length !== baseTests.length;
  document.getElementById("failedCount").textContent = isFiltered
    ? `(${fmt(filteredTests.length)} of ${fmt(baseTests.length)})`
    : `(${fmt(baseTests.length)})`;
  document.getElementById("failedFilterSummary").textContent = isFiltered
    ? `Showing ${fmt(filteredTests.length)} of ${fmt(baseTests.length)}`
    : "";

  if (filteredTests.length === 0) {
    container.innerHTML =
      '<p class="text-center filter-empty">No failed tests match these filters.</p>';
    return;
  }

  filteredTests.forEach((test, index) => {
    const testDiv = createFailedTestElement(test, index);
    container.appendChild(testDiv);
  });
}

// Show error message
function showError(message) {
  const container = document.querySelector(".container");
  const errorDiv = document.createElement("div");
  errorDiv.className = "error-message";
  errorDiv.style.position = "fixed";
  errorDiv.style.top = "20px";
  errorDiv.style.right = "20px";
  errorDiv.style.zIndex = "1001";
  errorDiv.textContent = message;

  container.appendChild(errorDiv);

  setTimeout(() => {
    errorDiv.remove();
  }, 5000);
}

// Show success message
function showSuccess(message) {
  const container = document.querySelector(".container");
  const successDiv = document.createElement("div");
  successDiv.className = "success-message";
  successDiv.style.position = "fixed";
  successDiv.style.top = "20px";
  successDiv.style.right = "20px";
  successDiv.style.zIndex = "1001";
  successDiv.style.backgroundColor = "#04c38d";
  successDiv.style.color = "white";
  successDiv.style.padding = "12px 20px";
  successDiv.style.borderRadius = "4px";
  successDiv.style.boxShadow = "0 2px 10px rgba(0,0,0,0.1)";
  successDiv.textContent = message;

  container.appendChild(successDiv);

  setTimeout(() => {
    successDiv.remove();
  }, 5000);
}

// Load theme from localStorage
function loadTheme() {
  const savedTheme = localStorage.getItem("dashboardTheme");
  if (savedTheme === "dark") {
    document.body.classList.add("dark-theme");
  }
}

// Toggle theme
function toggleTheme() {
  document.body.classList.toggle("dark-theme");
  const isDark = document.body.classList.contains("dark-theme");
  localStorage.setItem("dashboardTheme", isDark ? "dark" : "light");

  // Update charts if they exist
  if (connectorChart || distributionChart || avgDurationChart) {
    updateCharts();
  }
}

// Setup collapsible failed tests section
function setupFailedTestsCollapsible() {
  const failedSection = document.getElementById("failedTestsSection");
  const header = failedSection.querySelector("h2");

  header.addEventListener("click", () => {
    failedSection.classList.toggle("collapsed");
  });
}
