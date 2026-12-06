{
  name: 'Lightweight Charts',
  ready: function () {
    return !!(window.LightweightCharts && window.LightweightCharts.createChart);
  },
  sync: function (chart, c) {
    var library = window.LightweightCharts;
    var series = c.store.series || (c.store.series = []);
    c.datasets.forEach(function (dataset, index) {
      var entry = series[index];
      if (entry && entry.type !== dataset.type) {
        chart.removeSeries(entry.series);
        entry = null;
      }
      if (!entry) {
        var definition = library[dataset.type.charAt(0).toUpperCase() + dataset.type.slice(1) + 'Series'];
        if (!definition) {
          throw new Error('Lightweight Charts has no series of the type ' + dataset.type);
        }
        entry = { type: dataset.type, series: chart.addSeries(definition, dataset.options || {}, dataset.pane) };
        series[index] = entry;
      }
      entry.series.setData(dataset.data || []);
    });
    while (series.length > c.datasets.length) {
      chart.removeSeries(series.pop().series);
    }
    chart.timeScale().fitContent();
  },
  create: function (c) {
    var chart = window.LightweightCharts.createChart(c.el, c.options);
    this.sync(chart, c);
    return chart;
  },
  update: function (chart, c) {
    this.sync(chart, c);
  },
  destroy: function (chart) {
    chart.remove();
  }
}
