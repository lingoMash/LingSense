(function () {
  const palette = {
    blue: "#2563eb",
    teal: "#0f766e",
    rose: "#b83f58",
    gold: "#b7791f",
    line: "#e6ebf0",
    axis: "#475569"
  };
  const chartColors = [palette.blue, palette.teal, palette.gold, palette.rose, "#64748b", "#7c3aed"];

  function readJson(id) {
    const el = document.getElementById(id);
    if (!el) return null;
    try {
      return JSON.parse(el.textContent || "null");
    } catch (error) {
      console.warn("Invalid JSON block", id, error);
      return null;
    }
  }

  function pct(value) {
    return Number(value).toFixed(1) + "%";
  }

  function grid() {
    return { left: 58, right: 48, top: 52, bottom: 58, containLabel: true };
  }

  function marketOption(rows, type) {
    if (type === "bar") {
      return {
        animation: false,
        color: [palette.blue, palette.gold],
        tooltip: { trigger: "axis" },
        legend: { top: 8 },
        grid: grid(),
        xAxis: { type: "category", data: rows.map((row) => row.year) },
        yAxis: [
          { type: "value", name: "销量 百万辆", splitLine: { lineStyle: { color: palette.line } } },
          { type: "value", name: "渗透率", axisLabel: { formatter: (value) => value + "%" } }
        ],
        series: [
          { name: "销量", type: "bar", data: rows.map((row) => row.sales_m) },
          {
            name: "渗透率",
            type: "line",
            yAxisIndex: 1,
            data: rows.map((row) => row.penetration),
            lineStyle: { width: 3 }
          }
        ]
      };
    }

    return {
      animation: false,
      color: [palette.blue, palette.gold],
      tooltip: { trigger: "axis" },
      legend: { top: 8 },
      grid: grid(),
      xAxis: { type: "category", data: rows.map((row) => row.year) },
      yAxis: [
        { type: "value", name: "销量 百万辆", splitLine: { lineStyle: { color: palette.line } } },
        { type: "value", name: "渗透率", axisLabel: { formatter: (value) => value + "%" } }
      ],
      series: [
        {
          name: "销量",
          type: "line",
          smooth: true,
          data: rows.map((row) => row.sales_m),
          lineStyle: { width: 3 }
        },
        {
          name: "渗透率",
          type: "line",
          yAxisIndex: 1,
          smooth: true,
          data: rows.map((row) => row.penetration),
          lineStyle: { width: 3, type: "dashed" }
        }
      ]
    };
  }

  function shareOption(rows, type) {
    if (type === "pie") {
      return {
        animation: false,
        color: chartColors,
        tooltip: { trigger: "item", valueFormatter: (value) => pct(value) },
        legend: { bottom: 8, type: "scroll" },
        series: [
          {
            type: "pie",
            radius: ["42%", "70%"],
            center: ["50%", "42%"],
            data: rows.map((row) => ({ name: row.brand, value: row.share })),
            label: { formatter: (params) => params.name + "\n" + pct(params.value) }
          }
        ]
      };
    }

    const reversed = rows.slice().reverse();
    return {
      animation: false,
      color: [palette.teal],
      tooltip: {
        trigger: "axis",
        axisPointer: { type: "shadow" },
        valueFormatter: (value) => pct(value)
      },
      grid: { left: 92, right: 42, top: 28, bottom: 24, containLabel: true },
      xAxis: {
        type: "value",
        axisLabel: { formatter: (value) => value + "%" },
        splitLine: { lineStyle: { color: palette.line } }
      },
      yAxis: { type: "category", data: reversed.map((row) => row.brand) },
      series: [
        {
          name: "份额",
          type: "bar",
          data: reversed.map((row) => ({
            value: row.share,
            itemStyle: {
              color:
                row.brand === "比亚迪"
                  ? palette.teal
                  : row.brand === "特斯拉中国"
                    ? palette.rose
                    : palette.blue
            }
          })),
          label: { show: true, position: "right", formatter: (params) => pct(params.value) }
        }
      ]
    };
  }

  const deepBlue = "#1a3a5c";

  function marketGrowthOption(rows) {
    return {
      animation: false,
      color: [deepBlue, palette.gold],
      tooltip: {
        trigger: "axis",
        axisPointer: { type: "shadow" },
        valueFormatter: (value) => value + " 亿元"
      },
      legend: { top: 8 },
      grid: { left: 58, right: 48, top: 66, bottom: 42, containLabel: true },
      xAxis: {
        type: "category",
        data: rows.map((row) => row.market),
        axisLabel: { interval: 0, width: 190, overflow: "break", lineHeight: 16 }
      },
      yAxis: {
        type: "value",
        name: "市场规模（亿元）",
        splitLine: { lineStyle: { color: palette.line } }
      },
      series: [
        {
          name: "2025",
          type: "bar",
          barMaxWidth: 42,
          data: rows.map((row) => row.y2025),
          label: { show: true, position: "top", formatter: (params) => params.value + " 亿元" }
        },
        {
          name: "2029E",
          type: "bar",
          barMaxWidth: 42,
          data: rows.map((row) => row.y2029),
          label: { show: true, position: "top", formatter: (params) => params.value + " 亿元" }
        }
      ]
    };
  }

  function positioningOption(rows) {
    const quadrants = [
      {
        name: "可视化 · 治理较弱\n（通用 Agent 搭建）",
        start: { xAxis: -10, yAxis: 0 },
        end: { xAxis: 0, yAxis: 5 },
        color: "rgba(184, 63, 88, 0.055)"
      },
      {
        name: "可视化 · 治理较强\n（低代码 / 内部工具）",
        start: { xAxis: -10, yAxis: 5 },
        end: { xAxis: 0, yAxis: 10 },
        color: "rgba(183, 121, 31, 0.06)"
      },
      {
        name: "脚本原生 · 治理较弱\n（后台脚手架）",
        start: { xAxis: 0, yAxis: 0 },
        end: { xAxis: 10, yAxis: 5 },
        color: "rgba(100, 116, 139, 0.06)"
      },
      {
        name: "脚本原生 · 统一治理\n（受治理的扩展底座 · 空白位）",
        start: { xAxis: 0, yAxis: 5 },
        end: { xAxis: 10, yAxis: 10 },
        color: "rgba(26, 58, 92, 0.075)"
      }
    ];

    return {
      animation: false,
      tooltip: {
        trigger: "item",
        formatter: (params) => "<strong>" + params.data.name + "</strong><br/>" + params.data.note
      },
      grid: { left: 26, right: 42, top: 52, bottom: 46, containLabel: true },
      xAxis: {
        type: "value",
        min: -10,
        max: 10,
        interval: 5,
        name: "构建范式：可视化编排  ←——→  代码 / 脚本原生",
        nameLocation: "middle",
        nameGap: 28,
        nameTextStyle: { color: "#566173", fontSize: 12 },
        axisLabel: { show: false },
        axisTick: { show: false },
        splitLine: { lineStyle: { color: palette.line } },
        axisLine: { show: true, lineStyle: { color: "#c9ced6" } }
      },
      yAxis: {
        type: "value",
        min: 0,
        max: 10,
        interval: 5,
        name: "治理统一度：人 / 脚本 / Agent 共用权限、数据范围与审计",
        nameLocation: "middle",
        nameGap: 40,
        nameTextStyle: { color: "#566173", fontSize: 12 },
        axisLabel: { show: false },
        axisTick: { show: false },
        splitLine: { lineStyle: { color: palette.line } },
        axisLine: { show: true, lineStyle: { color: "#c9ced6" } }
      },
      series: [
        {
          type: "scatter",
          symbolSize: (value) => value[2] || 12,
          data: rows.map((row) => ({
            name: row.name,
            value: [row.x, row.y, row.size || 12],
            note: row.note,
            itemStyle: { color: row.color, opacity: 0.92 },
            label: { position: row.labelPosition || "right" }
          })),
          label: {
            show: true,
            formatter: (params) => params.name,
            color: "#2f302d",
            fontSize: 12
          },
          labelLayout: { hideOverlap: true },
          markArea: {
            silent: true,
            label: {
              show: true,
              position: "insideTopLeft",
              color: "#6b7280",
              fontSize: 11,
              lineHeight: 15,
              distance: 9
            },
            data: quadrants.map((q) => [
              {
                name: q.name,
                xAxis: q.start.xAxis,
                yAxis: q.start.yAxis,
                itemStyle: { color: q.color }
              },
              { xAxis: q.end.xAxis, yAxis: q.end.yAxis }
            ])
          }
        }
      ]
    };
  }

  function selfAuthoringOption(rows) {
    const quadrants = [
      {
        name: "强生成 · 弱治理\n（编码 Agent / 个人 Agent）",
        start: { xAxis: 0, yAxis: 5 },
        end: { xAxis: 5, yAxis: 10 },
        color: "rgba(184, 63, 88, 0.055)"
      },
      {
        name: "强治理 · 强自演化\n（受治理的自演化基座 · 空白位）",
        start: { xAxis: 5, yAxis: 5 },
        end: { xAxis: 10, yAxis: 10 },
        color: "rgba(26, 58, 92, 0.075)"
      },
      {
        name: "弱治理 · 弱自演化\n（传统脚手架 / 连接器）",
        start: { xAxis: 0, yAxis: 0 },
        end: { xAxis: 5, yAxis: 5 },
        color: "rgba(100, 116, 139, 0.06)"
      },
      {
        name: "强治理 · 弱自演化\n（身份治理 / AI 应用平台）",
        start: { xAxis: 5, yAxis: 0 },
        end: { xAxis: 10, yAxis: 5 },
        color: "rgba(183, 121, 31, 0.06)"
      }
    ];

    return {
      animation: false,
      tooltip: {
        trigger: "item",
        formatter: (params) => "<strong>" + params.data.name + "</strong><br/>" + params.data.note
      },
      grid: { left: 26, right: 42, top: 52, bottom: 46, containLabel: true },
      xAxis: {
        type: "value",
        min: 0,
        max: 10,
        interval: 5,
        name: "主体与调用治理：账号 / SSO  ←——→  组织级数据范围 + 审批 + 审计",
        nameLocation: "middle",
        nameGap: 28,
        nameTextStyle: { color: "#566173", fontSize: 12 },
        axisLabel: { show: false },
        axisTick: { show: false },
        splitLine: { lineStyle: { color: palette.line } },
        axisLine: { show: true, lineStyle: { color: "#c9ced6" } }
      },
      yAxis: {
        type: "value",
        min: 0,
        max: 10,
        interval: 5,
        name: "业务自演化能力：连接器 / 配置  ←——→  Agent 自编写并受控发布业务包",
        nameLocation: "middle",
        nameGap: 40,
        nameTextStyle: { color: "#566173", fontSize: 12 },
        axisLabel: { show: false },
        axisTick: { show: false },
        splitLine: { lineStyle: { color: palette.line } },
        axisLine: { show: true, lineStyle: { color: "#c9ced6" } }
      },
      series: [
        {
          type: "scatter",
          symbolSize: (value) => value[2] || 12,
          data: rows.map((row) => ({
            name: row.name,
            value: [row.x, row.y, row.size || 12],
            note: row.note,
            itemStyle: { color: row.color, opacity: 0.92 },
            label: { position: row.labelPosition || "right" }
          })),
          label: {
            show: true,
            formatter: (params) => params.name,
            color: "#2f302d",
            fontSize: 12
          },
          labelLayout: { hideOverlap: true },
          markArea: {
            silent: true,
            label: {
              show: true,
              position: "insideTopLeft",
              color: "#6b7280",
              fontSize: 11,
              lineHeight: 15,
              distance: 9
            },
            data: quadrants.map((q) => [
              {
                name: q.name,
                xAxis: q.start.xAxis,
                yAxis: q.start.yAxis,
                itemStyle: { color: q.color }
              },
              { xAxis: q.end.xAxis, yAxis: q.end.yAxis }
            ])
          }
        }
      ]
    };
  }

  function communityOption(rows) {
    const reversed = rows.slice().reverse();
    return {
      animation: false,
      tooltip: {
        trigger: "axis",
        axisPointer: { type: "shadow" },
        formatter: (params) => {
          const row = reversed[params[0].dataIndex];
          return "<strong>" + row.name + "</strong><br/>" + row.label + "<br/>" + row.note;
        }
      },
      grid: { left: 112, right: 108, top: 36, bottom: 32, containLabel: true },
      xAxis: {
        type: "value",
        name: "GitHub / Gitee Stars（万）",
        nameGap: 26,
        nameTextStyle: { color: "#566173", fontSize: 12 },
        splitLine: { lineStyle: { color: palette.line } }
      },
      yAxis: {
        type: "category",
        data: reversed.map((row) => row.name),
        axisTick: { show: false },
        axisLine: { lineStyle: { color: "#c9ced6" } }
      },
      series: [
        {
          type: "bar",
          barMaxWidth: 24,
          data: reversed.map((row) => ({
            value: row.value,
            itemStyle: {
              color: row.highlight ? deepBlue : "#9db2c8",
              borderRadius: [0, 4, 4, 0]
            }
          })),
          label: {
            show: true,
            position: "right",
            formatter: (params) => reversed[params.dataIndex].label,
            color: "#2f302d",
            fontSize: 12
          }
        }
      ]
    };
  }

  function setupToc() {
    const nav = document.querySelector(".toc-rail");
    const page = document.querySelector(".doc-page");
    if (!nav || !page) return;

    const targets = Array.from(
      page.querySelectorAll("header[id], section[id]")
    ).filter((block) => block.querySelector("h1, h2"));

    const lines = document.createElement("div");
    const popup = document.createElement("div");
    lines.className = "toc-lines";
    popup.className = "toc-popup";

    targets.forEach((target) => {
      const heading = target.querySelector("h1, h2");
      const label = heading.textContent.trim();
      const line = document.createElement("a");
      const link = document.createElement("a");
      line.className = "toc-line";
      line.href = "#" + target.id;
      line.dataset.target = target.id;
      line.setAttribute("aria-label", label);
      link.href = "#" + target.id;
      link.dataset.target = target.id;
      link.textContent = label;
      lines.appendChild(line);
      popup.appendChild(link);
    });

    nav.replaceChildren(lines, popup);
    const links = Array.from(nav.querySelectorAll("a[data-target]"));
    function setActive(id) {
      links.forEach((link) => link.classList.toggle("active", link.dataset.target === id));
    }

    if ("IntersectionObserver" in window) {
      const observer = new IntersectionObserver(
        (entries) => {
          const visible = entries
            .filter((entry) => entry.isIntersecting)
            .sort((a, b) => Math.abs(a.boundingClientRect.top) - Math.abs(b.boundingClientRect.top))[0];
          if (visible) setActive(visible.target.id);
        },
        { rootMargin: "-22% 0px -62% 0px", threshold: 0.01 }
      );
      targets.forEach((target) => observer.observe(target));
    } else if (links[0]) {
      links[0].classList.add("active");
    }
  }

  function setupCharts() {
    if (!window.echarts) return;
    const instances = [];
    document.querySelectorAll("[data-chart]").forEach((block) => {
      const canvas = block.querySelector(".chart-canvas");
      const dataId = block.getAttribute("data-data");
      const chartKind = block.getAttribute("data-chart");
      const initialType = block.getAttribute("data-type") || "line";
      const rows = readJson(dataId);
      if (!canvas || !rows) return;

      const chart = echarts.init(canvas, null, { renderer: "canvas" });
      function optionFor(type) {
        if (chartKind === "market-trend") return marketOption(rows, type);
        if (chartKind === "share-ranking") return shareOption(rows, type);
        if (chartKind === "market-growth") return marketGrowthOption(rows);
        if (chartKind === "positioning-matrix") return positioningOption(rows);
        if (chartKind === "self-authoring-matrix") return selfAuthoringOption(rows);
        if (chartKind === "community-ranking") return communityOption(rows);
        return {};
      }
      chart.setOption(optionFor(initialType), true);
      instances.push(chart);

      block.querySelectorAll("[data-chart-type]").forEach((button) => {
        button.classList.toggle("active", button.dataset.chartType === initialType);
        button.addEventListener("click", () => {
          block
            .querySelectorAll("[data-chart-type]")
            .forEach((item) => item.classList.toggle("active", item === button));
          chart.setOption(optionFor(button.dataset.chartType), true);
        });
      });
    });

    window.addEventListener("resize", () => {
      instances.forEach((chart) => chart.resize());
    });
  }

  function setupMermaid() {
    if (!window.mermaid || !document.querySelector(".mermaid")) return;
    window.mermaid.initialize({
      startOnLoad: true,
      securityLevel: "loose",
      theme: "base",
      themeVariables: {
        fontFamily: "-apple-system, BlinkMacSystemFont, Segoe UI, Helvetica Neue, Arial, sans-serif",
        primaryColor: "#eef4ff",
        primaryBorderColor: "#b9cdfd",
        primaryTextColor: "#2f302d",
        lineColor: "#9aa1ad",
        textColor: "#2f302d",
        mainBkg: "#ffffff",
        clusterBkg: "#f7f8fa",
        clusterBorder: "#e6e8ec"
      },
      flowchart: {
        htmlLabels: true,
        curve: "basis",
        padding: 14,
        nodeSpacing: 42,
        rankSpacing: 58
      }
    });
  }

  const lucideIcons = {
    maximize2: [
      ["path", { d: "M15 3h6v6" }],
      ["path", { d: "m21 3-7 7" }],
      ["path", { d: "m3 21 7-7" }],
      ["path", { d: "M9 21H3v-6" }]
    ],
    x: [
      ["path", { d: "M18 6 6 18" }],
      ["path", { d: "m6 6 12 12" }]
    ]
  };

  function lucideIcon(name) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("class", "lucide-icon");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("focusable", "false");
    (lucideIcons[name] || []).forEach(([tag, attrs]) => {
      const child = document.createElementNS("http://www.w3.org/2000/svg", tag);
      Object.entries(attrs).forEach(([key, value]) => child.setAttribute(key, value));
      svg.appendChild(child);
    });
    return svg;
  }

  function setupDiagramZoom() {
    const frames = Array.from(document.querySelectorAll(".mermaid-frame"));
    if (!frames.length) return;

    const lightbox = document.createElement("div");
    const panel = document.createElement("div");
    const close = document.createElement("button");
    const content = document.createElement("div");
    lightbox.className = "diagram-lightbox";
    panel.className = "diagram-lightbox-panel";
    close.className = "diagram-lightbox-close";
    close.type = "button";
    close.title = "Close";
    close.setAttribute("aria-label", "Close enlarged diagram");
    close.appendChild(lucideIcon("x"));
    content.className = "diagram-lightbox-content";
    panel.append(close, content);
    lightbox.appendChild(panel);
    document.body.appendChild(lightbox);

    function closeLightbox() {
      lightbox.classList.remove("open");
      content.replaceChildren();
      document.body.style.overflow = "";
    }

    function openLightbox(frame) {
      const svg = frame.querySelector("svg");
      const mermaidSource = frame.querySelector(".mermaid");
      const clone = svg ? svg.cloneNode(true) : mermaidSource ? mermaidSource.cloneNode(true) : null;
      if (!clone) return;
      content.replaceChildren(clone);
      lightbox.classList.add("open");
      document.body.style.overflow = "hidden";
      close.focus();
    }

    close.addEventListener("click", closeLightbox);
    lightbox.addEventListener("click", (event) => {
      if (event.target === lightbox) closeLightbox();
    });
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && lightbox.classList.contains("open")) closeLightbox();
    });

    frames.forEach((frame) => {
      if (frame.querySelector(".diagram-zoom-trigger")) return;
      const button = document.createElement("button");
      button.className = "diagram-zoom-trigger";
      button.type = "button";
      button.title = "Enlarge";
      button.setAttribute("aria-label", "Enlarge diagram");
      button.appendChild(lucideIcon("maximize2"));
      button.addEventListener("click", () => openLightbox(frame));
      frame.appendChild(button);
    });
  }

  document.addEventListener("DOMContentLoaded", () => {
    setupToc();
    setupMermaid();
    setupDiagramZoom();
    setupCharts();
  });
})();
