resource "aws_s3_bucket" "b" {
  bucket = "my-public-bucket"
  acl    = "public-read"
}
