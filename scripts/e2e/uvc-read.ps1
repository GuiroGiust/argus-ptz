# Read-only UVC pose probe (Windows): prints {"pan":P,"tilt":T,"zoom":Z} raw device units via DirectShow
# IAMCameraControl::Get on the first video device whose friendly name contains -Match. Never calls Set.
param([string]$Match = 'OBSBOT')
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Runtime.InteropServices.ComTypes;
[ComImport, Guid("29840822-5B84-11D0-BD3B-00A0C911CE86"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IE2eDevEnum { [PreserveSig] int CreateClassEnumerator([In] ref Guid cls, out IEnumMoniker e, int flags); }
[ComImport, Guid("C6E13370-30AC-11d0-A18C-00A0C9118956"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IE2eCamCtl {
  [PreserveSig] int GetRange(int p, out int min, out int max, out int step, out int def, out int flags);
  [PreserveSig] int Set(int p, int v, int flags);
  [PreserveSig] int Get(int p, out int v, out int flags); }
[ComImport, Guid("55272A00-42CB-11CE-8135-00AA004BB851"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IE2eBag { [PreserveSig] int Read([MarshalAs(UnmanagedType.LPWStr)] string n, out object v, IntPtr log); [PreserveSig] int Write(string n, ref object v); }
public static class E2eUvcRead {
  public static string Pose(string match) {
    var de = (IE2eDevEnum)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("62BE5D10-60EB-11d0-BD3B-00A0C911CE86")));
    var cat = new Guid("860BB310-5D01-11d0-BD3B-00A0C911CE86"); IEnumMoniker em; de.CreateClassEnumerator(ref cat, out em, 0);
    var m = new IMoniker[1];
    while (em != null && em.Next(1, m, IntPtr.Zero) == 0) {
      object bag; var bagId = typeof(IE2eBag).GUID; m[0].BindToStorage(null, null, ref bagId, out bag);
      object name; ((IE2eBag)bag).Read("FriendlyName", out name, IntPtr.Zero);
      if (!((string)name).Contains(match)) continue;
      object f; var bf = new Guid("56a86895-0ad4-11ce-b03a-0020af0ba770"); m[0].BindToObject(null, null, ref bf, out f);
      var c = (IE2eCamCtl)f; int p, t, z, fl;
      int h1 = c.Get(0, out p, out fl), h2 = c.Get(1, out t, out fl), h3 = c.Get(3, out z, out fl);
      Marshal.ReleaseComObject(c);
      if (h1 != 0 || h2 != 0) throw new Exception("Get failed hr=" + h1 + "/" + h2);
      return "{\"pan\":" + p + ",\"tilt\":" + t + ",\"zoom\":" + (h3 == 0 ? z.ToString() : "null") + "}";
    }
    throw new Exception("no video device matching '" + match + "'");
  } }
'@
[E2eUvcRead]::Pose($Match)
