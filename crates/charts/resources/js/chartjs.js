{
  name: 'Chart.js',
  ready: function () {
    return typeof window.Chart === 'function';
  },
  create: function (c) {
    var canvas = document.createElement('canvas');
    c.el.appendChild(canvas);
    return new window.Chart(canvas, {
      type: c.type || (c.datasets[0] && c.datasets[0].type) || 'line',
      data: { labels: c.labels, datasets: c.datasets },
      options: c.options,
      plugins: c.extra.plugins || []
    });
  },
  update: function (chart, c) {
    chart.data.labels = c.labels;
    chart.data.datasets = c.datasets;
    chart.update();
  },
  destroy: function (chart) {
    chart.destroy();
  }
}
