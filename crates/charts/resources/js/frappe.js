{
  name: 'Frappe Charts',
  ready: function () {
    return !!(window['frappe-charts'] && window['frappe-charts'].Chart);
  },
  create: function (c) {
    var special = c.extra.special || [];
    var type = c.type || 'axis-mixed';
    if (!c.type) {
      c.datasets.some(function (dataset) {
        if (special.indexOf(dataset.chartType) < 0) {
          return false;
        }
        type = dataset.chartType;
        return true;
      });
    }
    return new window['frappe-charts'].Chart(
      c.el,
      Object.assign(
        { height: c.el.clientHeight || 400, type: type, data: { labels: c.labels, datasets: c.datasets } },
        c.options
      )
    );
  },
  update: function (chart, c) {
    chart.update({ labels: c.labels, datasets: c.datasets });
  },
  destroy: function (chart) {
    if (typeof chart.destroy === 'function') {
      chart.destroy();
    }
  }
}
