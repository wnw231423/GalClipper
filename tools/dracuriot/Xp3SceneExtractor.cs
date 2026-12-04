using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;
using GameRes;
using GameRes.Formats.KiriKiri;

internal static class Xp3SceneExtractor
{
    private static readonly string[] PackOrder =
    {
        "data", "video", "fgimage", "image", "voice", "evimage",
        "steam", "upgrade", "upgrade2", "upgrade3", "adult", "adult2"
    };

    private static readonly HashSet<string> ScenePacks = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
    {
        "data", "upgrade", "adult"
    };

    private static readonly Regex ManifestEntryRegex = new Regex(
        "(?m)^ \"([^\"]+\\.(?:ks|txt))\"=>\\(const\\)%\\[",
        RegexOptions.Compiled
    );

    public static int Main(string[] args)
    {
        if (args.Length != 2)
        {
            Console.Error.WriteLine("Usage: Xp3SceneExtractor.exe <gameDir> <workDir>");
            return 2;
        }

        string gameDir = Path.GetFullPath(args[0]);
        string workDir = Path.GetFullPath(args[1]);
        string scenesDir = Path.Combine(workDir, "scenes");
        Directory.CreateDirectory(scenesDir);

        string profileJson = File.ReadAllText(Path.Combine(workDir, "profile.json"), Encoding.ASCII);
        var serializer = new JavaScriptSerializer();
        var profile = serializer.Deserialize<Dictionary<string, object>>(profileJson);

        var scheme = new CxScheme
        {
            Mask = Convert.ToUInt32(profile["m_mask"]),
            Offset = Convert.ToUInt32(profile["m_offset"]),
            PrologOrder = ToUInt32Array(profile["PrologOrder"]),
            OddBranchOrder = ToUInt32Array(profile["OddBranchOrder"]),
            EvenBranchOrder = ToUInt32Array(profile["EvenBranchOrder"]),
            ControlBlock = ToUInt32Array(profile["ControlBlock"])
        };

        var format = new HxCrypt(scheme)
        {
            FilterKey = Convert.ToUInt64(profile["FilterKey"]),
            RandomType = Convert.ToInt32(profile["RandomType"]),
            NamesFile = "dracu-scenes.lst",
            IndexKeyDict = new Dictionary<string, HxIndexKey>()
        };

        var keyDictObj = (Dictionary<string, object>)profile["IndexKeyDict"];
        foreach (var kv in keyDictObj)
        {
            var inner = (Dictionary<string, object>)kv.Value;
            format.IndexKeyDict.Add(kv.Key, new HxIndexKey
            {
                Key1 = Convert.ToUInt32(inner["Key1"]),
                Key2 = Convert.ToUInt32(inner["Key2"])
            });
        }

        FormatCatalog.Instance.ParametersRequest += delegate(object sender, ParametersRequestEventArgs request)
        {
            var options = new Xp3Options { Scheme = format };
            request.Options = options;
            request.InputResult = true;
        };

        var knownOrder = new HashSet<string>(PackOrder, StringComparer.OrdinalIgnoreCase);
        foreach (string xp3Path in Directory.GetFiles(gameDir, "*.xp3"))
        {
            string baseName = Path.GetFileNameWithoutExtension(xp3Path);
            if (!knownOrder.Contains(baseName))
            {
                throw new InvalidOperationException("Unknown overlay order for " + Path.GetFileName(xp3Path));
            }
        }

        var opener = new Xp3Opener();
        foreach (string packName in PackOrder)
        {
            string xp3Path = Path.Combine(gameDir, packName + ".xp3");
            if (!File.Exists(xp3Path))
            {
                continue;
            }

            using (var view = new ArcView(xp3Path))
            using (var archive = opener.TryOpen(view))
            {
                if (archive == null)
                {
                    throw new InvalidOperationException("Could not read " + packName + ".xp3");
                }

                var files = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                var manifest = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

                foreach (Entry entry in archive.Dir)
                {
                    var xp3Entry = entry as Xp3Entry;
                    if ((xp3Entry == null || xp3Entry.Extra == null) && !string.Equals(entry.Name, "startup.tjs", StringComparison.OrdinalIgnoreCase))
                    {
                        throw new InvalidOperationException("Unresolved archive entry in " + packName + ".xp3");
                    }

                    if (!entry.Name.EndsWith(".scn", StringComparison.OrdinalIgnoreCase))
                    {
                        if (ScenePacks.Contains(packName))
                        {
                            CollectSceneManifest(archive, entry, manifest);
                        }
                        continue;
                    }

                    string fileName = Path.GetFileName(entry.Name);
                    if (!files.Add(fileName))
                    {
                        throw new InvalidOperationException("Duplicate scene in " + packName + ".xp3 (" + fileName + ")");
                    }

                    string outPath = Path.Combine(scenesDir, fileName);
                    using (Stream source = archive.OpenEntry(entry))
                    using (FileStream output = File.Create(outPath))
                    {
                        source.CopyTo(output);
                    }
                }

                if (ScenePacks.Contains(packName) && (manifest.Count == 0 || !files.SetEquals(manifest)))
                {
                    throw new InvalidOperationException(
                        string.Format(
                            "Scene manifest mismatch in {0}.xp3 (found {1}, expected {2})",
                            packName, files.Count, manifest.Count
                        )
                    );
                }
            }
        }

        return 0;
    }

    private static uint[] ToUInt32Array(object raw)
    {
        var list = (ArrayList)raw;
        var result = new uint[list.Count];
        for (int i = 0; i < list.Count; i++)
        {
            result[i] = Convert.ToUInt32(list[i]);
        }
        return result;
    }

    private static void CollectSceneManifest(ArcFile archive, Entry entry, HashSet<string> manifest)
    {
        if (entry.UnpackedSize < 24 || entry.UnpackedSize > 65536)
        {
            return;
        }
        using (Stream stream = archive.OpenEntry(entry))
        using (var reader = new BinaryReader(stream))
        {
            byte[] prefix = reader.ReadBytes(20);
            if (!Encoding.Unicode.GetString(prefix).EndsWith("(const)%[", StringComparison.Ordinal))
            {
                return;
            }
            byte[] rest = reader.ReadBytes(65536);
            string body = Encoding.Unicode.GetString(rest);
            foreach (Match m in ManifestEntryRegex.Matches(body))
            {
                manifest.Add(m.Groups[1].Value + ".scn");
            }
        }
    }
}
