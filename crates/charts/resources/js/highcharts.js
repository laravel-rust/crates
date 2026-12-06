{
  name: 'Highcharts',
  ready: function () {
    return !!(window.Highcharts && window.Highcharts.Chart);
  },
  create: function (c) {
    var chart = new window.Highcharts.Chart(c.el, Object.assign({ series: c.datasets }, c.options));
    if (c.relabel && chart.xAxis[0]) {
      chart.xAxis[0].setCategories(c.labels);
    }
    return chart;
  },
  update: function (chart, c) {
    if (c.relabel && chart.xAxis[0]) {
      chart.xAxis[0].setCategories(c.labels, false);
    }
    chart.update({ series: c.datasets }, true, true);
  },
  destroy: function (chart) {
    chart.destroy();
  }
}
