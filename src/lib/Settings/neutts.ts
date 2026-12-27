/** What the `neutts_info` command answers. */
export interface NeuTtsInfo {
  /** This install can run it: Linux, with the helper program beside the app. */
  available: boolean;
  voices: { name: string; gender: string; language: string; transcript: string }[];
  languages: { code: string; name: string }[];
  license_note: string;
  license: string;
}
