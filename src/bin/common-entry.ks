*entry
[syscurrent name="start"]
[initscene msgmode]
[linemode]
[scenestart storage=&tf.start_storage target=&tf.start_target]
[eval exp="gcSeek()"]
[syscurrent name="game"]
[jump storage="start.ks" target=*envplay]
