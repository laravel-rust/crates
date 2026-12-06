{
  name: 'FusionCharts',
  ready: function () {
    return typeof window.FusionCharts === 'function';
  },
  // A chart of many series reads `categories` and `dataset`. A chart of one series, such as
  // a pie, reads `data`, where every point carries its own label. Both are filled in.
  fill: function (source, c) {
    source.categories = [{
      category: c.labels.map(function (label) {
        return { label: String(label) };
      })
    }];
    source.dataset = c.datasets;
    if (c.store.single) {
      var first = c.datasets[0];
      source.data = (first && first.data ? first.data : []).map(function (point, index) {
        var label = point.label === undefined || point.label === null ? c.labels[index] : point.label;
        return Object.assign({}, point, { label: label === undefined ? '' : String(label) });
      });
    }
    return source;
  },
  create: function (c) {
    var keep = c.extra.keep || [];
    var combo = c.extra.combo || 'mscombi2d';
    var type = c.type || (c.datasets[0] && c.datasets[0].renderAs) || combo;
    c.store.single = keep.indexOf(type) >= 0;
    if (!c.store.single) {
      type = combo;
    }
    var chart = new window.FusionCharts({
      type: type,
      renderAt: c.el.id,
      dataFormat: 'json',
      width: '100%',
      height: '100%',
      dataSource: this.fill({ chart: c.options }, c)
    });
    chart.render();
    return chart;
  },
  update: function (chart, c) {
    chart.setChartData(this.fill(chart.getChartData('json'), c), 'json');
  },
  destroy: function (chart) {
    chart.dispose();
  }
}
