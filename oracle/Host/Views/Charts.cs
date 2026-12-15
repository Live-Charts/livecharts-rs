using LiveChartsGeneratedCode;

namespace LvcEngine;

// The concrete controls, one per chart kind of the spec ("chart": ...).
public sealed class CartesianChart : SourceGenCartesianChart { }

// (-p:LvcKinds leaves out the kinds not in the build, SIZE-LITE.md)
#if !LVC_NO_PIE
public sealed class PieChart : SourceGenPieChart { }
#endif
#if !LVC_NO_POLAR
public sealed class PolarChart : SourceGenPolarChart { }
#endif
#if !LVC_NO_MAP
public sealed class GeoMap : SourceGenMapChart { }
#endif
#if !LVC_NO_TREEMAP
public sealed class TreemapChart : SourceGenTreemapChart { }
#endif
#if !LVC_NO_SANKEY
public sealed class SankeyChart : SourceGenSankeyChart { }
#endif
