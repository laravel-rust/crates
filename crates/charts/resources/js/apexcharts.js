{
  name: 'ApexCharts',
  ready: function () {
    return typeof window.ApexCharts === 'function';
  },
  circular: ['pie', 'donut', 'radialBar', 'polarArea'],
  apply: function (options, c) {
    c.store.labels = c.labels;
    if (this.circular.indexOf(options.chart && options.chart.type) >= 0) {
      options.series = c.datasets[0] ? c.datasets[0].data : [];
      if (c.labels.length) {
        options.labels = c.labels;
      }
      return options;
    }
    options.series = c.datasets;
    if (c.labels.length) {
      options.xaxis = Object.assign({}, options.xaxis, { categories: c.labels });
    }
    return options;
  },
  // ApexCharts writes the label of a category into its tooltip as HTML. Unless the page
  // brings a formatter of its own, the label is escaped first, so it stays text.
  guard: function (options, c) {
    var axis = options.xaxis || {};
    if (Array.isArray(axis) || (axis.type !== undefined && axis.type !== 'category')) {
      return options;
    }
    var store = c.store;
    var tooltip = options.tooltip = Object.assign({}, options.tooltip);
    tooltip.x = Object.assign({}, tooltip.x);
    if (tooltip.x.formatter === undefined) {
      tooltip.x.formatter = function (value, hovered) {
        var index = hovered ? hovered.dataPointIndex : undefined;
        var series = hovered && hovered.w && hovered.w.config.series[hovered.seriesIndex];
        var point = series && series.data ? series.data[index] : undefined;
        var label = value;
        if (store.labels && store.labels[index] !== undefined) {
          label = store.labels[index];
        } else if (point && typeof point === 'object' && !Array.isArray(point) && point.x !== undefined) {
          label = point.x;
        }
        return String(label).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
      };
    }
    return options;
  },
  create: function (c) {
    var chart = new window.ApexCharts(c.el, this.guard(this.apply(c.options, c), c));
    chart.render();
    return chart;
  },
  update: function (chart, c) {
    chart.updateOptions(this.apply({ chart: { type: chart.w.config.chart.type } }, c));
  },
  destroy: function (chart) {
    chart.destroy();
  }
}
