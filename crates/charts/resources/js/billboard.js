{
  name: 'Billboard.js',
  ready: function () {
    return !!(window.bb && window.bb.generate);
  },
  data: function (c) {
    var data = { columns: [], types: {}, colors: {}, axes: {} };
    c.datasets.forEach(function (dataset) {
      (dataset.columns || []).forEach(function (column, index) {
        data.columns.push(column);
        data.types[column[0]] = dataset.type;
        if (dataset.color) {
          data.colors[column[0]] = Array.isArray(dataset.color) ? dataset.color[index] : dataset.color;
        }
        if (dataset.axis) {
          data.axes[column[0]] = dataset.axis;
        }
      });
    });
    return data;
  },
  // Billboard.js reads names and categories as HTML in its tooltip. Unless the page brings
  // formatters of its own, they are escaped first, so they stay text.
  guard: function (options, c) {
    var store = c.store;
    var text = function (value) {
      return String(value).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    };
    var tooltip = options.tooltip = Object.assign({}, options.tooltip);
    var format = tooltip.format = Object.assign({}, tooltip.format);
    var axis = (options.axis && options.axis.x) || {};
    if (format.name === undefined) {
      format.name = function (name) {
        return text(name);
      };
    }
    if (format.title === undefined && axis.type === 'category') {
      format.title = function (index) {
        var categories = store.chart ? store.chart.categories() : [];
        return text(categories[index] === undefined ? index : categories[index]);
      };
    }
    return options;
  },
  create: function (c) {
    var options = this.guard(Object.assign({ bindto: c.el }, c.options), c);
    options.data = Object.assign(this.data(c), c.options.data || {});
    var chart = window.bb.generate(options);
    c.store.chart = chart;
    if (c.relabel) {
      chart.categories(c.labels);
    }
    return chart;
  },
  update: function (chart, c) {
    var data = this.data(c);
    if (c.relabel) {
      data.categories = c.labels;
    }
    data.unload = true;
    chart.load(data);
  },
  destroy: function (chart) {
    chart.destroy();
  }
}
