# v0.0.6

## Yenilikler
- **Menüler (ZArchiver stili):** alt sayfa menüleri (başlık + ince çizgi + simgeler), FAB'dan açılan mini FAB'lar (klasör / arşiv / dosya), yeni klasör/dosya diyaloğu, seçim listeleri.
- **Arşiv oluşturucu:** biçim (7z, zip, tar, tar.bz2, tar.gz, tar.xz, tar.lz4, tar.zstd), düzey (No compression → Ultra), şifreleme (ZipCrypto, AES-128/192/256; 7z AES-256 ve dosya adları), bölünmüş arşiv (`.001`, 1/5/10/50/100MB veya özel), kaynakları sil, ayrı arşivler, hedef klasör.
- **Arşiv seçim modu:** "0 / 3" + toplam boyut, ✓ FAB, ince vurgu çizgisi.
- **Arama:** renkli çipler, ilerleme çizgisi, "No files found".
- **Dosya/klasör uzun-kısa basış menüleri** ZArchiver sırasıyla.
- **Kısa bildirimler** (toast), **ilerleme penceresi** (HIDE, ekranı açık tut).
- **Waypoint'ler** (üst yola dokun): varsayılanlar + kendi eklediklerin, depolama kullanımı.
- **Görünüm/sıralama paneli:** Detailed, Compact, Grid, Hidden; Name, Size, Date, Type, Desc.
- **Hızlı kaydırma:** sürüklerken harf balonu.
- **Geri tuşu:** bir üst klasör; en üstte iki kez basınca çıkış.
- **İkonlar:** zip, rar, 7z, txt, bilinmeyen dosya; uygulama ikonu.
- Kenardan kenara pencere (durum çubuğu altı araç çubuğu rengi).

## Bilinen sınırlar
- Dosyayı harici uygulamayla açma, APK yükleme, paylaşma yok (FileProvider gerekiyor).
- RAR sadece ikon; RAR açma/oluşturma yok. ZSTD yazma "en hızlı" kalitesinde (kütüphane sınırı), okuma tamam.
- ZIP bölme `.zip.001` biçiminde (bayt bölme); klasik `.z01` değil.
- HIDE: işlem arka planda sürer, üstte ince ilerleme çizgisi görünür; bildirim çubuğu bildirimi yok.
- Resim önizleme küçük resimleri yok.
